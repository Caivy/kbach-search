//! Hybrid search. Pinned lexical tiers always rank above scored results, filename before content
//! (Gety's order): 6 exact filename / exact identifier, 5 filename prefix, 4 filename contains the query
//! or every query word, 3 content substring incl. mid-word Khmer, 2 short-query content match.
//! Equal hits prefer the most recently modified file. Scored results use DigUp's `z + 2·coverage^1.5` (ID-like: `0.5·z + 4·coverage^1.5`),
//! or the Python MVP's reciprocal-rank fusion with `Rank::Rrf`.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::Result;
use rayon::prelude::*;
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;

use crate::embed::{self, model_spec, Embedder, ModelSpec, DEFAULT_MODEL_ID};
use crate::index::Index;
use crate::passage_location::PassageLocation;
use crate::textnorm::{clip, is_id_like, is_identifier_query, norm, snippet_around, terms};

const RRF_K: f32 = 60.0;
const TOP_PER_MODEL: usize = 5;
const MIN_MEANING_FILES: usize = 3;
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
    mtime: i64,
    #[serde(skip)]
    pid: Option<i64>,
    #[serde(skip)]
    needle: Option<String>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct HitRank {
    pub filename: bool,
    pub tier: u8,
    pub score: f32,
    pub bm25: Option<f64>,
    pub mtime: i64,
}

impl HitRank {
    /// Best matches sort first. The caller breaks remaining ties by path.
    pub fn compare(&self, other: &Self) -> std::cmp::Ordering {
        other
            .filename
            .cmp(&self.filename)
            .then(other.tier.cmp(&self.tier))
            .then(other.score.total_cmp(&self.score))
            .then(
                self.bm25
                    .unwrap_or(f64::MAX)
                    .total_cmp(&other.bm25.unwrap_or(f64::MAX)),
            )
            .then(other.mtime.cmp(&self.mtime))
    }
}

impl Hit {
    fn new(path: String, mtime: i64) -> Hit {
        Hit {
            path,
            mtime,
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
        }
    }

    pub fn passage_location(&self) -> PassageLocation {
        PassageLocation::from_label(&self.loc)
    }

    pub(crate) fn is_filename_match(&self) -> bool {
        self.pid.is_none()
    }

    pub(crate) fn is_keyword_match(&self) -> bool {
        self.needle.is_some()
    }

    pub fn rank(&self) -> HitRank {
        HitRank {
            filename: self.is_filename_match(),
            tier: self.tier,
            score: self.score,
            bm25: self.bm25,
            mtime: self.mtime,
        }
    }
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
    mtime: i64,
}

/// A folder that holds an indexed file: its normalised name and its newest file's mtime.
struct FolderInfo {
    name: String,
    mtime: i64,
}

/// A passage that matched, with its file read in the same statement so the two always agree.
struct PassageMatch {
    pid: i64,
    file: i64,
    /// 0 is the filename passage: matched for coverage, never reported as a content match.
    ord: i64,
    bm25: f64,
}

/// Searches one index while another connection may still be writing it. Every map is keyed by
/// `files.id`; rows the indexer added since the last `refresh` are skipped, never looked up blindly.
pub struct Searcher {
    conn: Connection,
    files: HashMap<i64, FileInfo>,
    /// The folders above every file in `files`, by relative path. Kept in step with `files`.
    folders: HashMap<String, FolderInfo>,
    max_file_id: i64,
    mat: Vec<f32>,
    row_pid: Vec<i64>,
    row_file: Vec<i64>,
    files_with_vec: usize,
    vectors_done: i64,
    vectors_loaded: Option<Instant>,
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

/// Filename tiers 6 (exact), 5 (prefix) and 4 (contains the query or every query word).
fn name_tier(name: &str, stem: &str, q: &str, words: &[String]) -> Option<(u8, &'static str)> {
    Some(if name == q || stem == q {
        (6, "exact filename")
    } else if name.starts_with(q) || stem.starts_with(q) {
        (5, "filename prefix")
    } else if name.contains(q) {
        (4, "filename substring")
    } else if words.len() > 1 && words.iter().all(|w| name.contains(w.as_str())) {
        (4, "filename words")
    } else {
        return None;
    })
}

/// Records every folder above the file at `path` (relative, `/`- or `\`-separated), each
/// with the newest mtime of the files under it. Stops at the first folder already that new,
/// since every folder above it is too.
fn add_folders(folders: &mut HashMap<String, FolderInfo>, path: &str, mtime: i64) {
    let mut path = path;
    while let Some(cut) = path.rfind(['/', '\\']) {
        path = &path[..cut];
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
        match folders.get_mut(path) {
            Some(f) if f.mtime >= mtime => return,
            Some(f) => f.mtime = mtime,
            None => {
                folders.insert(path.to_string(), FolderInfo { name: norm(name), mtime });
            }
        }
    }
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
        Self::open_inner(idx, model_path, spec, include_filename, true)
    }

    pub(crate) fn open_keywords(idx: Index, model_path: &Path) -> Result<Searcher> {
        Self::open_inner(idx, model_path, model_spec(DEFAULT_MODEL_ID)?, true, false)
    }

    fn open_inner(
        idx: Index,
        model_path: &Path,
        spec: &'static ModelSpec,
        include_filename: bool,
        load_vectors: bool,
    ) -> Result<Searcher> {
        let t0 = Instant::now();
        let mut searcher = Searcher {
            index_fingerprint: idx.meta("fingerprint"),
            conn: idx.conn,
            spec,
            include_filename,
            files: HashMap::new(),
            folders: HashMap::new(),
            max_file_id: 0,
            mat: Vec::new(),
            row_pid: Vec::new(),
            row_file: Vec::new(),
            files_with_vec: 0,
            vectors_done: -1,
            vectors_loaded: None,
            model_path: model_path.to_path_buf(),
            embedder: None,
            force_cpu: false,
            qcache: HashMap::new(),
            open_ms: 0.0,
            model_ms: 0.0,
        };
        searcher.refresh()?;
        if load_vectors {
            searcher.refresh_vectors(Duration::ZERO)?;
        }
        searcher.open_ms = t0.elapsed().as_secs_f64() * 1e3;
        Ok(searcher)
    }

    /// Picks up files the indexer added since the last call, reading only the new rows. A full
    /// reload happens only when files were removed. Cheap enough to call before every query.
    pub fn refresh(&mut self) -> Result<()> {
        let (count, max): (i64, i64) = self.conn.query_row(
            "SELECT count(*), coalesce(max(id), 0) FROM files",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if max != self.max_file_id {
            self.load_files_after(self.max_file_id)?;
        }
        if self.files.len() as i64 != count {
            self.files.clear();
            self.folders.clear();
            self.load_files_after(0)?;
        }
        Ok(())
    }

    fn load_files_after(&mut self, id: i64) -> Result<()> {
        let mut st = self.conn.prepare_cached(
            "SELECT id, path, name_norm, stem_norm, coalesce(mtime_ns, 0) FROM files WHERE id > ?1",
        )?;
        let rows = st.query_map([id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                FileInfo {
                    path: r.get(1)?,
                    name: r.get(2)?,
                    stem: r.get(3)?,
                    mtime: r.get(4)?,
                },
            ))
        })?;
        self.max_file_id = id;
        for row in rows {
            let (id, info) = row?;
            self.max_file_id = self.max_file_id.max(id);
            add_folders(&mut self.folders, &info.path, info.mtime);
            self.files.insert(id, info);
        }
        Ok(())
    }

    /// Reloads meaning vectors when more passages have been embedded, at most once per `every`.
    /// Only passages with a vector are read, never the passage text.
    pub fn refresh_vectors(&mut self, every: Duration) -> Result<()> {
        if self.files_with_vec >= MIN_MEANING_FILES
            && self
                .vectors_loaded
                .is_some_and(|loaded| loaded.elapsed() < every)
        {
            return Ok(());
        }
        let done: i64 = self.conn.query_row(
            "SELECT count(*) FROM passages WHERE embed='done'",
            [],
            |r| r.get(0),
        )?;
        self.vectors_loaded = Some(Instant::now());
        if done == self.vectors_done {
            return Ok(());
        }
        let fingerprint: Option<String> = self
            .conn
            .query_row("SELECT value FROM meta WHERE key='fingerprint'", [], |r| {
                r.get(0)
            })
            .optional()?;
        if fingerprint != self.index_fingerprint {
            self.embedder = None;
            self.qcache.clear();
            self.index_fingerprint = fingerprint;
        }
        let (mut mat, mut row_pid, mut row_file) = (Vec::new(), Vec::new(), Vec::new());
        let mut st = self
            .conn
            .prepare("SELECT id, file_id, vec FROM passages WHERE embed='done'")?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            if let Some(b) = r.get_ref(2)?.as_blob_or_null()? {
                if b.len() == self.spec.dim * 2 {
                    embed::from_f16_bytes(b, &mut mat);
                    row_pid.push(r.get(0)?);
                    row_file.push(r.get(1)?);
                }
            }
        }
        drop(rows);
        drop(st);
        self.files_with_vec = row_file.iter().collect::<HashSet<_>>().len();
        (self.mat, self.row_pid, self.row_file) = (mat, row_pid, row_file);
        self.vectors_done = done;
        Ok(())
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

    fn fts_rows(&self, sql_match: &str) -> Result<Vec<PassageMatch>> {
        let mut st = self.conn.prepare_cached(
            "SELECT fts.rowid, bm25(fts), p.file_id, p.ord FROM fts JOIN passages p ON p.id = fts.rowid
             WHERE fts MATCH ?1",
        )?;
        let rows = st.query_map([sql_match], |r| {
            Ok(PassageMatch {
                pid: r.get(0)?,
                bm25: r.get(1)?,
                file: r.get(2)?,
                ord: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Passages containing normalised `t` anywhere: trigram FTS for >= 3 code points, else a LIKE-style scan.
    fn containing(&self, t: &str) -> Result<Vec<PassageMatch>> {
        if t.chars().count() >= 3 {
            return self.fts_rows(&fts_phrase(t));
        }
        let mut st = self.conn.prepare_cached(
            "SELECT fts.rowid, p.file_id, p.ord FROM fts JOIN passages p ON p.id = fts.rowid
             WHERE instr(fts.body, ?1) > 0 LIMIT 2000",
        )?;
        let rows = st.query_map([t], |r| {
            Ok(PassageMatch {
                pid: r.get(0)?,
                file: r.get(1)?,
                ord: r.get(2)?,
                bm25: 0.0,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Records a match for file `id`; a file newer than the last `refresh` waits for the next query.
    fn put(
        &self,
        hits: &mut HashMap<i64, Hit>,
        id: i64,
        tier: u8,
        reason: &str,
        pid: Option<i64>,
        needle: Option<&str>,
    ) {
        let Some(file) = self.files.get(&id) else {
            return;
        };
        let h = hits
            .entry(id)
            .or_insert_with(|| Hit::new(file.path.clone(), file.mtime));
        if tier > h.tier || (tier == h.tier && h.reason.is_empty()) {
            h.tier = tier;
            h.reason = reason.to_string();
            h.pid = pid;
            h.needle = needle.map(str::to_string);
        }
    }

    /// Filename tiers 6 (exact), 5 (prefix) and 4 (contains the query or every query word), from
    /// the in-memory file names alone.
    fn name_tiers(&self, q: &str, hits: &mut HashMap<i64, Hit>) {
        let words = terms(q);
        let names: Vec<(i64, u8, &str)> = self
            .files
            .par_iter()
            .filter_map(|(id, f)| {
                let (tier, reason) = name_tier(&f.name, &f.stem, q, &words)?;
                Some((*id, tier, reason))
            })
            .collect();
        for (id, tier, reason) in names {
            self.put(hits, id, tier, reason, None, None);
        }
    }

    /// The files and folders whose names match `query`, best first, up to `top`: the filename
    /// hits a full `search` returns, plus the folders that hold indexed files, without any
    /// document-content, full-text or meaning work.
    pub fn search_names(&mut self, query: &str, top: usize) -> Result<Vec<Hit>> {
        let q = norm(query).trim().to_string();
        let mut hits: HashMap<i64, Hit> = HashMap::new();
        self.refresh()?;
        let mut out = Vec::new();
        if q.chars().count() >= 2 {
            self.name_tiers(&q, &mut hits);
            let words = terms(&q);
            out = self
                .folders
                .par_iter()
                .filter_map(|(path, f)| {
                    let (tier, reason) = name_tier(&f.name, &f.name, &q, &words)?;
                    let mut hit = Hit::new(path.clone(), f.mtime);
                    hit.tier = tier;
                    hit.reason = reason.replace("filename", "folder name");
                    Some(hit)
                })
                .collect();
        }
        out.extend(hits.into_values());
        let compare = |a: &Hit, b: &Hit| a.rank().compare(&b.rank()).then(a.path.cmp(&b.path));
        if top < out.len() {
            out.select_nth_unstable_by(top, compare);
            out.truncate(top);
        }
        out.sort_unstable_by(compare);
        for h in out.iter_mut() {
            self.fill_location(h)?;
        }
        Ok(out)
    }

    fn lexical_tiers(&self, query: &str, q: &str, hits: &mut HashMap<i64, Hit>) -> Result<()> {
        let qlen = q.chars().count();
        if qlen < 2 {
            return Ok(());
        }
        self.name_tiers(q, hits);
        if is_identifier_query(query) {
            let mut st = self.conn.prepare_cached(
                "SELECT i.passage_id, i.ident = ?1, p.file_id FROM idents i JOIN passages p ON p.id = i.passage_id
                 WHERE i.ident >= ?1 AND i.ident < ?2",
            )?;
            let hi = format!("{q}\u{10ffff}");
            let rows: Vec<(i64, bool, i64)> = st
                .query_map([q, hi.as_str()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<_>>()?;
            for (pid, exact, file) in rows {
                if exact {
                    self.put(hits, file, 6, "exact identifier", Some(pid), Some(q));
                } else if qlen >= 3 {
                    self.put(hits, file, 3, "identifier prefix", Some(pid), Some(q));
                }
            }
        }
        let (tier, reason) = if qlen >= 3 {
            (3, "content substring")
        } else {
            (2, "short content match")
        };
        for m in self.containing(q)? {
            if m.ord != 0 {
                self.put(hits, m.file, tier, reason, Some(m.pid), Some(q));
            }
        }
        Ok(())
    }

    /// Best cosine per file (and which passage), for files that have vectors.
    fn semantic(&self, qv: &[f32]) -> HashMap<i64, (f32, i64)> {
        let mut best: HashMap<i64, (f32, i64)> = HashMap::new();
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
        let mut hits: HashMap<i64, Hit> = HashMap::new();
        self.refresh()?;
        self.lexical_tiers(query, &q, &mut hits)?;

        // Word coverage + BM25 over the trigram index (DigUp mode only).
        let mut cov: HashMap<i64, f32> = HashMap::new();
        let mut bm: HashMap<i64, (f64, i64)> = HashMap::new();
        let ts = terms(&q);
        if o.rank == Rank::Digup && !ts.is_empty() {
            let mut first_pid: HashMap<i64, (i64, String)> = HashMap::new();
            for t in &ts {
                let mut seen = HashSet::new();
                for m in self.containing(t)? {
                    if seen.insert(m.file) {
                        *cov.entry(m.file).or_default() += 1.0 / ts.len() as f32;
                        first_pid.entry(m.file).or_insert((m.pid, t.clone()));
                    }
                }
            }
            let long: Vec<String> = ts
                .iter()
                .filter(|t| t.chars().count() >= 3)
                .map(|t| fts_phrase(t))
                .collect();
            if !long.is_empty() {
                for m in self.fts_rows(&long.join(" OR "))? {
                    let e = bm.entry(m.file).or_insert((f64::MAX, m.pid));
                    if m.bm25 < e.0 {
                        *e = (m.bm25, m.pid);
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
                    self.put(&mut hits, *fi, 0, "", Some(pid), needle.as_deref());
                    if let Some(h) = hits.get_mut(fi) {
                        h.coverage = *c;
                        h.bm25 = bm.get(fi).map(|b| b.0);
                    }
                }
            }
        }
        tm.lexical_ms = t0.elapsed().as_secs_f64() * 1e3;

        // Meaning. Identifier-shaped queries are lexical-only: embeddings only add noise there.
        let meaning_query = o.meaning && !is_identifier_query(query) && !q.is_empty();
        if meaning_query {
            self.refresh_vectors(Duration::from_secs(30))?;
        }
        let use_meaning = meaning_query && self.files_with_vec >= MIN_MEANING_FILES;
        let mut zs: HashMap<i64, (f32, f32, i64)> = HashMap::new();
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
                        self.put(&mut hits, *fi, 0, "", Some(*pid), None);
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
                    let mut ranked: Vec<(&i64, &(f32, f32, i64))> = zs.iter().collect();
                    ranked.sort_by(|a, b| b.1 .1.total_cmp(&a.1 .1));
                    for (r, (fi, (z, c, pid))) in ranked.into_iter().take(TOP_PER_MODEL).enumerate()
                    {
                        if !hits.contains_key(fi) {
                            self.put(&mut hits, *fi, 0, "meaning", Some(*pid), None);
                        }
                        let Some(h) = hits.get_mut(fi) else { continue };
                        h.z = Some(*z);
                        h.cos = Some(*c);
                        h.score += 1.0 / (RRF_K + r as f32 + 1.0);
                    }
                }
            }
        }

        let mut out: Vec<Hit> = hits.into_values().collect();
        let top_scored = out
            .iter()
            .filter(|h| h.tier == 0)
            .map(|h| h.score)
            .fold(0.0, f32::max);
        let compare = |a: &Hit, b: &Hit| a.rank().compare(&b.rank()).then(a.path.cmp(&b.path));
        if o.top < out.len() {
            out.select_nth_unstable_by(o.top, compare);
            out.truncate(o.top);
        }
        out.sort_unstable_by(compare);
        for h in out.iter_mut() {
            if h.tier == 0 {
                h.weak = h.score < 0.5 * top_scored;
            }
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
        // The indexer may have re-extracted the file since the match; show it by name then.
        let Some((ord, text, locs)): Option<(i64, String, String)> = st
            .query_row([pid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()?
        else {
            h.pid = None;
            return self.fill_location(h);
        };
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
