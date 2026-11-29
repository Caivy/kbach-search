//! Hybrid search. Pinned lexical tiers (5 exact identifier / exact filename, 4 filename prefix,
//! 3 filename / content substring incl. mid-word Khmer, 2 short-query content match) always rank above
//! scored results. Scored results use DigUp's `z + 2·coverage^1.5` (ID-like: `0.5·z + 4·coverage^1.5`),
//! or the Python MVP's reciprocal-rank fusion with `Rank::Rrf`.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Instant;

use anyhow::Result;
use rayon::prelude::*;
use rusqlite::Connection;
use serde::Serialize;

use crate::embed::{self, model_spec, Embedder, ModelSpec, DEFAULT_MODEL_ID};
use crate::index::Index;
use crate::textnorm::{clip, is_id_like, is_identifier_query, norm, snippet_around, terms};

const RRF_K: f32 = 60.0;
const TOP_PER_MODEL: usize = 5;
pub const DEFAULT_GATE: f32 = 1.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum, Serialize)]
pub enum Rank {
    /// DigUp: z-score of best passage cosine + word coverage
    Digup,
    /// Python MVP: lexical tiers pinned, then meaning ranks fused by reciprocal rank
    Rrf,
}

#[derive(Debug, Clone, Copy)]
pub struct Opts {
    pub meaning: bool,
    pub rank: Rank,
    pub top: usize,
    pub gate: f32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Hit {
    pub path: String,
    pub tier: u8,
    pub reason: String,
    pub loc: String,
    pub snippet: String,
    pub score: f32,
    pub coverage: f32,
    pub z: Option<f32>,
    pub cos: Option<f32>,
    /// Best FTS5 BM25 of the file's passages for the query terms (lower is better); breaks score ties.
    pub bm25: Option<f64>,
    /// DigUp folds results scoring under half the top scored hit into "weaker matches".
    pub weak: bool,
    #[serde(skip)]
    pid: Option<i64>,
    #[serde(skip)]
    needle: Option<String>,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct Timing {
    pub lexical_ms: f64,
    pub embed_ms: f64,
    pub semantic_ms: f64,
    pub total_ms: f64,
    pub embed_cached: bool,
}

struct FileInfo {
    path: String,
    name: String,
    stem: String,
}

pub struct Searcher {
    conn: Connection,
    files: Vec<FileInfo>,
    pid_file: HashMap<i64, usize>,
    /// Filename passages (ord 0): matched for coverage, but not reported as "content substring".
    name_pids: HashSet<i64>,
    mat: Vec<f32>,
    row_pid: Vec<i64>,
    row_file: Vec<usize>,
    files_with_vec: usize,
    model_path: std::path::PathBuf,
    spec: &'static ModelSpec,
    include_filename: bool,
    /// Fingerprint of the model that produced the stored vectors (None before the first embed).
    index_fingerprint: Option<String>,
    embedder: Option<Embedder>,
    force_cpu: bool,
    qcache: HashMap<String, Vec<f32>>,
    pub open_ms: f64,
    pub model_ms: f64,
}

fn fts_phrase(t: &str) -> String {
    format!("\"{}\"", t.replace('"', "\"\""))
}

impl Searcher {
    pub fn set_force_cpu(&mut self, force_cpu: bool) {
        if self.force_cpu != force_cpu {
            self.embedder = None;
        }
        self.force_cpu = force_cpu;
    }

    pub fn open(idx: Index, model_path: &Path) -> Result<Searcher> {
        Self::open_spec(idx, model_path, model_spec(DEFAULT_MODEL_ID)?, true)
    }

    pub fn open_spec(
        idx: Index,
        model_path: &Path,
        spec: &'static ModelSpec,
        include_filename: bool,
    ) -> Result<Searcher> {
        let t0 = Instant::now();
        let index_fingerprint = idx.meta("fingerprint");
        let conn = idx.conn;
        let mut files = Vec::new();
        let mut file_idx = HashMap::new();
        {
            let mut st =
                conn.prepare("SELECT id, path, name_norm, stem_norm FROM files ORDER BY path")?;
            let rows = st.query_map([], |r| {
                Ok((r.get::<_, i64>(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?;
            for r in rows {
                let (id, path, name, stem) = r?;
                file_idx.insert(id, files.len());
                files.push(FileInfo { path, name, stem });
            }
        }
        let (mut pid_file, mut name_pids) = (HashMap::new(), HashSet::new());
        let (mut mat, mut row_pid, mut row_file) = (Vec::new(), Vec::new(), Vec::new());
        {
            let mut st = conn.prepare("SELECT id, file_id, ord, vec FROM passages")?;
            let mut rows = st.query([])?;
            while let Some(r) = rows.next()? {
                let (pid, fid, ord): (i64, i64, i64) = (r.get(0)?, r.get(1)?, r.get(2)?);
                let fi = file_idx[&fid];
                pid_file.insert(pid, fi);
                if ord == 0 {
                    name_pids.insert(pid);
                }
                if let Some(b) = r.get_ref(3)?.as_blob_or_null()? {
                    if b.len() == spec.dim * 2 {
                        embed::from_f16_bytes(b, &mut mat);
                        row_pid.push(pid);
                        row_file.push(fi);
                    }
                }
            }
        }
        let files_with_vec = row_file.iter().collect::<HashSet<_>>().len();
        Ok(Searcher {
            conn,
            spec,
            include_filename,
            files,
            pid_file,
            name_pids,
            mat,
            row_pid,
            row_file,
            files_with_vec,
            model_path: model_path.to_path_buf(),
            index_fingerprint,
            embedder: None,
            force_cpu: false,
            qcache: HashMap::new(),
            open_ms: t0.elapsed().as_secs_f64() * 1e3,
            model_ms: 0.0,
        })
    }

    pub fn n_files(&self) -> usize {
        self.files.len()
    }

    pub fn n_vectors(&self) -> usize {
        self.row_pid.len()
    }

    pub fn has_vectors(&self) -> bool {
        !self.row_pid.is_empty()
    }

    /// Load the model now (otherwise on the first meaning query).
    pub fn load_model(&mut self) -> Result<()> {
        if self.embedder.is_none() {
            let t0 = Instant::now();
            let emb = Embedder::load_spec(
                &self.model_path,
                self.force_cpu,
                self.spec,
                self.include_filename,
            )?;
            if let Some(fp) = self.index_fingerprint.as_deref() {
                anyhow::ensure!(
                    fp == emb.fingerprint,
                    "the index vectors were made by `{fp}` but the loaded model is `{}`; re-run `kbach-rs index` with this model or pass the original --model",
                    emb.fingerprint
                );
            }
            self.embedder = Some(emb);
            self.model_ms = t0.elapsed().as_secs_f64() * 1e3;
        }
        Ok(())
    }

    /// Query vector, cached per query string (DigUp's embed-ahead: the resident process embeds on pause).
    pub fn query_vec(&mut self, query: &str) -> Result<(Vec<f32>, bool)> {
        if let Some(v) = self.qcache.get(query) {
            return Ok((v.clone(), true));
        }
        self.load_model()?;
        let v = self
            .embedder
            .as_mut()
            .unwrap()
            .embed_one(&self.spec.query_prompt(query))?;
        self.qcache.insert(query.to_string(), v.clone());
        Ok((v, false))
    }

    fn fts_rows(&self, sql_match: &str) -> Result<Vec<(i64, f64)>> {
        let mut st = self
            .conn
            .prepare_cached("SELECT rowid, bm25(fts) FROM fts WHERE fts MATCH ?1")?;
        let rows = st.query_map([sql_match], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Passages containing normalised `t` anywhere: trigram FTS for >= 3 code points, else a LIKE-style scan.
    fn containing(&self, t: &str) -> Result<Vec<i64>> {
        if t.chars().count() >= 3 {
            return Ok(self
                .fts_rows(&fts_phrase(t))?
                .into_iter()
                .map(|r| r.0)
                .collect());
        }
        let mut st = self
            .conn
            .prepare_cached("SELECT rowid FROM fts WHERE instr(body, ?1) > 0 LIMIT 2000")?;
        let rows = st.query_map([t], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn put(
        hits: &mut HashMap<usize, Hit>,
        fi: usize,
        path: &str,
        tier: u8,
        reason: &str,
        pid: Option<i64>,
        needle: Option<&str>,
    ) {
        let h = hits.entry(fi).or_insert_with(|| Hit {
            path: path.to_string(),
            tier: 0,
            reason: String::new(),
            loc: String::new(),
            snippet: String::new(),
            score: 0.0,
            coverage: 0.0,
            z: None,
            cos: None,
            bm25: None,
            weak: false,
            pid: None,
            needle: None,
        });
        if tier > h.tier || (tier == h.tier && h.reason.is_empty()) {
            h.tier = tier;
            h.reason = reason.to_string();
            h.pid = pid;
            h.needle = needle.map(str::to_string);
        }
    }

    fn lexical_tiers(&self, query: &str, q: &str, hits: &mut HashMap<usize, Hit>) -> Result<()> {
        let qlen = q.chars().count();
        if qlen < 2 {
            return Ok(());
        }
        let names: Vec<_> = self
            .files
            .par_iter()
            .enumerate()
            .filter(|(_, f)| f.name.contains(q) || f.stem == q)
            .collect();
        for (fi, f) in names {
            if f.name == q || f.stem == q {
                Self::put(hits, fi, &f.path, 5, "exact filename", None, None);
            } else if f.name.starts_with(q) || f.stem.starts_with(q) {
                Self::put(hits, fi, &f.path, 4, "filename prefix", None, None);
            } else if f.name.contains(q) {
                Self::put(hits, fi, &f.path, 3, "filename substring", None, None);
            }
        }
        if is_identifier_query(query) {
            let mut st = self.conn.prepare_cached(
                "SELECT passage_id, ident = ?1 FROM idents WHERE ident >= ?1 AND ident < ?2",
            )?;
            let hi = format!("{q}\u{10ffff}");
            let rows: Vec<(i64, bool)> = st
                .query_map([q, hi.as_str()], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            for (pid, exact) in rows {
                let fi = self.pid_file[&pid];
                if exact {
                    Self::put(
                        hits,
                        fi,
                        &self.files[fi].path,
                        5,
                        "exact identifier",
                        Some(pid),
                        Some(q),
                    );
                } else if qlen >= 3 {
                    Self::put(
                        hits,
                        fi,
                        &self.files[fi].path,
                        3,
                        "identifier prefix",
                        Some(pid),
                        Some(q),
                    );
                }
            }
        }
        let (tier, reason) = if qlen >= 3 {
            (3, "content substring")
        } else {
            (2, "short content match")
        };
        for pid in self.containing(q)? {
            if !self.name_pids.contains(&pid) {
                let fi = self.pid_file[&pid];
                Self::put(
                    hits,
                    fi,
                    &self.files[fi].path,
                    tier,
                    reason,
                    Some(pid),
                    Some(q),
                );
            }
        }
        Ok(())
    }

    /// Best cosine per file (and which passage), for files that have vectors.
    fn semantic(&self, qv: &[f32]) -> HashMap<usize, (f32, i64)> {
        let mut best: HashMap<usize, (f32, i64)> = HashMap::new();
        for (row, v) in self.mat.chunks_exact(self.spec.dim).enumerate() {
            let s: f32 = v.iter().zip(qv).map(|(a, b)| a * b).sum();
            let e = best.entry(self.row_file[row]).or_insert((f32::MIN, 0));
            if s > e.0 {
                *e = (s, self.row_pid[row]);
            }
        }
        best
    }

    pub fn search(&mut self, query: &str, o: Opts) -> Result<(Vec<Hit>, Timing)> {
        let t0 = Instant::now();
        let mut tm = Timing::default();
        let q = norm(query).trim().to_string();
        let mut hits: HashMap<usize, Hit> = HashMap::new();
        self.lexical_tiers(query, &q, &mut hits)?;

        // Word coverage + BM25 over the trigram index (DigUp mode only).
        let mut cov: HashMap<usize, f32> = HashMap::new();
        let mut bm: HashMap<usize, (f64, i64)> = HashMap::new();
        let ts = terms(&q);
        if o.rank == Rank::Digup && !ts.is_empty() {
            let mut first_pid: HashMap<usize, (i64, String)> = HashMap::new();
            for t in &ts {
                let mut seen = HashSet::new();
                for pid in self.containing(t)? {
                    let fi = self.pid_file[&pid];
                    if seen.insert(fi) {
                        *cov.entry(fi).or_default() += 1.0 / ts.len() as f32;
                        first_pid.entry(fi).or_insert((pid, t.clone()));
                    }
                }
            }
            let long: Vec<String> = ts
                .iter()
                .filter(|t| t.chars().count() >= 3)
                .map(|t| fts_phrase(t))
                .collect();
            if !long.is_empty() {
                for (pid, score) in self.fts_rows(&long.join(" OR "))? {
                    let fi = self.pid_file[&pid];
                    let e = bm.entry(fi).or_insert((f64::MAX, pid));
                    if score < e.0 {
                        *e = (score, pid);
                    }
                }
            }
            for (fi, (b, _)) in &bm {
                if let Some(h) = hits.get_mut(fi) {
                    h.bm25 = Some(*b);
                }
            }
            for (fi, c) in &cov {
                if let Some(h) = hits.get_mut(fi) {
                    h.coverage = *c;
                }
                if *c >= 0.5 && !hits.contains_key(fi) {
                    let (pid, t) = bm
                        .get(fi)
                        .map(|(_, p)| (*p, None))
                        .unwrap_or((first_pid[fi].0, Some(first_pid[fi].1.clone())));
                    let needle = t.or_else(|| ts.first().cloned());
                    Self::put(
                        &mut hits,
                        *fi,
                        &self.files[*fi].path,
                        0,
                        "",
                        Some(pid),
                        needle.as_deref(),
                    );
                    let h = hits.get_mut(fi).unwrap();
                    h.coverage = *c;
                    h.bm25 = bm.get(fi).map(|b| b.0);
                }
            }
        }
        tm.lexical_ms = t0.elapsed().as_secs_f64() * 1e3;

        // Meaning. Identifier-shaped queries are lexical-only: embeddings only add noise there.
        let use_meaning =
            o.meaning && !is_identifier_query(query) && self.files_with_vec >= 3 && !q.is_empty();
        let mut zs: HashMap<usize, (f32, f32, i64)> = HashMap::new();
        if use_meaning {
            let te = Instant::now();
            let (qv, cached) = self.query_vec(query)?;
            tm.embed_ms = te.elapsed().as_secs_f64() * 1e3;
            tm.embed_cached = cached;
            let ts0 = Instant::now();
            let best = self.semantic(&qv);
            let vals: Vec<f32> = best.values().map(|v| v.0).collect();
            let n = vals.len() as f32;
            let mean = vals.iter().sum::<f32>() / n;
            let std = (vals.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / n).sqrt();
            let sd = match o.rank {
                Rank::Digup => std.max(0.02),
                Rank::Rrf => {
                    if std > 0.0 {
                        std
                    } else {
                        1.0
                    }
                }
            };
            for (fi, (c, pid)) in &best {
                zs.insert(*fi, ((c - mean) / sd, *c, *pid));
            }
            tm.semantic_ms = ts0.elapsed().as_secs_f64() * 1e3;
        }

        match o.rank {
            Rank::Digup => {
                let (wz, wc) = if is_id_like(&q) {
                    (0.5, 4.0)
                } else {
                    (1.0, 2.0)
                };
                for (fi, (z, c, pid)) in &zs {
                    if *z >= o.gate && !hits.contains_key(fi) {
                        Self::put(
                            &mut hits,
                            *fi,
                            &self.files[*fi].path,
                            0,
                            "",
                            Some(*pid),
                            None,
                        );
                    }
                    if let Some(h) = hits.get_mut(fi) {
                        h.z = Some(*z);
                        h.cos = Some(*c);
                        if h.tier == 0 && h.pid.is_none() {
                            h.pid = Some(*pid);
                        }
                        if h.tier == 0 && *z >= o.gate && h.coverage < 0.5 {
                            h.pid = Some(*pid);
                            h.needle = None;
                        }
                    }
                }
                for h in hits.values_mut() {
                    h.score = wz * h.z.unwrap_or(0.0).max(0.0) + wc * h.coverage.powf(1.5);
                    if h.tier == 0 {
                        h.reason = match (h.z.is_some_and(|z| z >= o.gate), h.coverage >= 0.5) {
                            (true, true) => "meaning + words",
                            (true, false) => "meaning",
                            _ => "words",
                        }
                        .into();
                    }
                }
            }
            Rank::Rrf => {
                let top_z = zs.values().map(|v| v.0).fold(f32::MIN, f32::max);
                if !zs.is_empty() && top_z >= o.gate {
                    let mut ranked: Vec<(&usize, &(f32, f32, i64))> = zs.iter().collect();
                    ranked.sort_by(|a, b| b.1 .1.total_cmp(&a.1 .1));
                    for (r, (fi, (z, c, pid))) in ranked.into_iter().take(TOP_PER_MODEL).enumerate()
                    {
                        if !hits.contains_key(fi) {
                            Self::put(
                                &mut hits,
                                *fi,
                                &self.files[*fi].path,
                                0,
                                "meaning",
                                Some(*pid),
                                None,
                            );
                        }
                        let h = hits.get_mut(fi).unwrap();
                        h.z = Some(*z);
                        h.cos = Some(*c);
                        h.score += 1.0 / (RRF_K + r as f32 + 1.0);
                    }
                }
            }
        }

        let mut out: Vec<Hit> = hits.into_values().collect();
        out.sort_by(|a, b| {
            let bm = |h: &Hit| h.bm25.unwrap_or(f64::MAX);
            b.tier
                .cmp(&a.tier)
                .then(b.score.total_cmp(&a.score))
                .then(bm(a).total_cmp(&bm(b)))
                .then(a.path.cmp(&b.path))
        });
        let top_scored = out
            .iter()
            .filter(|h| h.tier == 0)
            .map(|h| h.score)
            .fold(0.0, f32::max);
        for h in out.iter_mut().filter(|h| h.tier == 0) {
            h.weak = h.score < 0.5 * top_scored;
        }
        out.truncate(o.top);
        for h in out.iter_mut() {
            self.fill_location(h)?;
        }
        tm.total_ms = t0.elapsed().as_secs_f64() * 1e3;
        Ok((out, tm))
    }

    /// Point a hit at the exact unit (row / page / line) of its passage that contains the match.
    fn fill_location(&self, h: &mut Hit) -> Result<()> {
        let Some(pid) = h.pid else {
            h.loc = "filename".into();
            h.snippet = Path::new(&h.path)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into();
            return Ok(());
        };
        let mut st = self
            .conn
            .prepare_cached("SELECT ord, text, unit_locs FROM passages WHERE id=?1")?;
        let (ord, text, locs): (i64, String, String) =
            st.query_row([pid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        let lines: Vec<&str> = text.split('\n').collect();
        let locs: Vec<&str> = locs.split('\n').collect();
        if ord == 0 {
            h.loc = "path".into();
            h.snippet = text;
            return Ok(());
        }
        let needle = h.needle.as_deref().unwrap_or("");
        let pick = lines
            .iter()
            .position(|l| !needle.is_empty() && norm(l).contains(needle))
            .or_else(|| locs.iter().position(|l| !l.ends_with(" header")))
            .unwrap_or(0);
        h.loc = locs.get(pick).unwrap_or(&"").to_string();
        h.snippet = if needle.is_empty() {
            clip(lines[pick], 140)
        } else {
            snippet_around(lines[pick], needle, 140)
        };
        Ok(())
    }
}
