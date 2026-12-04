//! One SQLite file per indexed folder: `files`, `passages` (float16 `vec` BLOB), `idents`, and an FTS5
//! trigram table over normalised passage text (filename passages included). Incremental: a file is
//! re-read only when size+mtime changed and then its sha256 changed. Vectors are reused by input hash.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Instant, UNIX_EPOCH};

use anyhow::{Context, Result};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use sha1::Digest as _;

use crate::embed::{self, Embedder};
use crate::extract::{self, Kind, Section, Unit};
use crate::textnorm::{approx_words, has_words, identifiers, norm};

pub const CHUNK_CHARS: usize = 1800;
/// DigUp-style first pass: at most this many vectors per file; later passages wait as `deferred`
/// (keyword-searchable) until `index --all-vectors`.
pub const FIRST_PASS_VECTORS: usize = 40;
const EXTRACTION_BATCH_SIZE: usize = 64;
const SCHEMA: i64 = 1;
/// Bump when extraction or chunking output changes: every file is then re-read on the next scan
/// (vectors of passages whose text did not change are reused).
const EXTRACT_VERSION: &str = "6";

pub fn cache_base() -> PathBuf {
    std::env::var_os("KBACH_RS_CACHE")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            #[cfg(windows)]
            {
                PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default())
                    .join("kbach-search")
            }
            #[cfg(not(windows))]
            {
                PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".cache/kbach-rs")
            }
        })
}

pub fn default_db(root: &Path) -> PathBuf {
    let h = sha1::Sha1::digest(root.to_string_lossy().as_bytes());
    let hex: String = h.iter().take(6).map(|b| format!("{b:02x}")).collect();
    cache_base().join(hex).join("index.sqlite")
}

/// Why a passage has (or lacks) a vector. Stored as text in `passages.embed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmbedState {
    Pending,
    Done,
    /// letters < 20% of non-space characters (number tables, data dumps)
    Numeric,
    /// fewer than 4 words: short text collapses to the model's generic centre
    Short,
    /// the filename passage: the filename is already the `title:` of every passage vector
    Filename,
    /// beyond the first-pass budget for this file
    Deferred,
}

impl EmbedState {
    pub fn as_str(self) -> &'static str {
        match self {
            EmbedState::Pending => "pending",
            EmbedState::Done => "done",
            EmbedState::Numeric => "skip-numeric",
            EmbedState::Short => "skip-short",
            EmbedState::Filename => "skip-filename",
            EmbedState::Deferred => "deferred",
        }
    }
}

pub fn embed_state_for(text: &str) -> EmbedState {
    if !has_words(text) {
        EmbedState::Numeric
    } else if approx_words(text) < 4 {
        EmbedState::Short
    } else {
        EmbedState::Pending
    }
}

#[derive(Debug, Clone)]
pub struct Passage {
    pub loc: String,
    pub text: String,
    /// One location per line of `text` (each line is one extracted unit).
    pub unit_locs: Vec<String>,
}

/// Location label for a run of units: `sheet 'X' row 2–40`, `line 1–25`, or `a – b`.
fn span_loc(first: &str, last: &str) -> String {
    if first == last {
        return first.to_string();
    }
    let common = first
        .char_indices()
        .zip(last.chars())
        .take_while(|((_, a), b)| a == b)
        .last();
    if let Some(((i, c), _)) = common {
        let cut = first[..i + c.len_utf8()]
            .rfind(' ')
            .map(|p| p + 1)
            .unwrap_or(0);
        if cut > 0 && first[..cut] == last[..cut] {
            return format!("{}{}–{}", &first[..cut], &first[cut..], &last[cut..]);
        }
    }
    format!("{first} – {last}")
}

fn split_long(u: &Unit) -> Vec<Unit> {
    if u.text.chars().count() <= CHUNK_CHARS {
        return vec![u.clone()];
    }
    let mut parts: Vec<String> = Vec::new();
    let mut cur = String::new();
    let text = u.text.replace('។', "។\n").replace(". ", ".\n");
    for piece in text.lines() {
        let words: Vec<&str> = if piece.chars().count() > CHUNK_CHARS {
            piece.split(' ').collect()
        } else {
            vec![piece]
        };
        for w in words {
            if !cur.is_empty() && cur.chars().count() + w.chars().count() + 1 > CHUNK_CHARS {
                parts.push(std::mem::take(&mut cur));
            }
            if w.chars().count() > CHUNK_CHARS {
                let cs: Vec<char> = w.chars().collect();
                for c in cs.chunks(CHUNK_CHARS) {
                    parts.push(c.iter().collect());
                }
                continue;
            }
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(w);
        }
    }
    if !cur.is_empty() {
        parts.push(cur);
    }
    let n = parts.len();
    parts
        .into_iter()
        .enumerate()
        .map(|(i, t)| Unit {
            loc: if n > 1 {
                format!("{} (part {})", u.loc, i + 1)
            } else {
                u.loc.clone()
            },
            text: t,
        })
        .collect()
}

/// Groups each section's units into passages of up to ~1,800 chars, the section head first in each.
pub fn chunk(sections: &[Section]) -> Vec<Passage> {
    let mut out = Vec::new();
    for sec in sections {
        let head_len = sec
            .head
            .as_ref()
            .map(|h| h.text.chars().count() + 1)
            .unwrap_or(0);
        let mut cur: Vec<Unit> = Vec::new();
        let mut len = head_len;
        let flush = |cur: &mut Vec<Unit>, out: &mut Vec<Passage>| {
            if cur.is_empty() {
                return;
            }
            let loc = span_loc(&cur[0].loc, &cur[cur.len() - 1].loc);
            let mut lines: Vec<&Unit> = Vec::new();
            if let Some(h) = &sec.head {
                lines.push(h);
            }
            lines.extend(cur.iter());
            out.push(Passage {
                loc,
                text: lines
                    .iter()
                    .map(|u| u.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
                unit_locs: lines.iter().map(|u| u.loc.clone()).collect(),
            });
            cur.clear();
        };
        for u in sec.units.iter().flat_map(split_long) {
            let ul = u.text.chars().count() + 1;
            if !cur.is_empty() && len + ul > CHUNK_CHARS {
                flush(&mut cur, &mut out);
                len = head_len;
            }
            len += ul;
            cur.push(u);
        }
        flush(&mut cur, &mut out);
    }
    out
}

pub struct Index {
    pub root: PathBuf,
    pub db_path: PathBuf,
    pub conn: Connection,
}

#[derive(Debug, Default)]
pub struct ScanStats {
    pub new: usize,
    pub changed: usize,
    pub unchanged: usize,
    pub removed: usize,
    pub errors: usize,
    pub passages_added: usize,
    pub vectors_reused: usize,
    /// extension -> count of files not indexed at all (images, executables, …)
    pub skipped: BTreeMap<String, usize>,
    pub seconds: f64,
}

#[derive(Debug, Default)]
pub struct EmbedStats {
    pub embedded_now: usize,
    pub total_done: usize,
    pub skipped_numeric: usize,
    pub skipped_short: usize,
    pub deferred: usize,
    pub seconds: f64,
}

pub(crate) const EMBED_BATCH: usize = 64;

pub(crate) struct PendingPassage {
    pub(crate) id: i64,
    pub(crate) mtime_ns: i64,
    pub(crate) ord: i64,
    path: String,
    text: String,
    state: String,
}

pub(crate) fn embed_group<'a>(
    emb: &mut Embedder,
    group: impl Iterator<Item = &'a PendingPassage>,
) -> Result<Vec<Vec<f32>>> {
    let inputs: Vec<_> = group
        .map(|p| {
            let name = Path::new(&p.path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&p.path);
            emb.spec
                .doc_prompt(name, &p.text, p.ord == 0, emb.include_filename)
        })
        .collect();
    let vectors = emb.embed(&inputs)?;
    anyhow::ensure!(
        vectors.len() == inputs.len(),
        "embedding returned the wrong number of vectors"
    );
    Ok(vectors)
}

/// Takes the write lock up front. A deferred transaction that reads before it writes fails with
/// SQLITE_BUSY_SNAPSHOT when another connection (the embedding thread) commits in between.
fn begin_immediate(conn: &Connection) -> rusqlite::Result<rusqlite::Transaction<'_>> {
    rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)
}

fn file_sha256(p: &Path) -> Result<String> {
    let mut h = sha2::Sha256::new();
    let mut f = std::fs::File::open(p)?;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = std::io::Read::read(&mut f, &mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Title used in the document prompt: the relative path without extension (folders carry meaning,
/// e.g. `Sale Report 2018/2017/June-20211`).
pub fn title_of(rel: &str) -> String {
    let p = Path::new(rel);
    match p.extension() {
        Some(ext) => rel[..rel.len() - ext.len() - 1].to_string(),
        None => rel.to_string(),
    }
}

fn vkey(input: &str) -> String {
    let h = sha1::Sha1::digest(input.as_bytes());
    h.iter().map(|b| format!("{b:02x}")).collect()
}

struct PreparedFile {
    size: i64,
    mtime: i64,
    kind: Kind,
    outcome: PreparedOutcome,
}
enum PreparedOutcome {
    Unchanged,
    Hashed {
        sha: String,
        extraction: Result<extract::Extraction>,
    },
}

impl Index {
    pub fn open(root: &Path, db: Option<&Path>) -> Result<Index> {
        let root = root
            .canonicalize()
            .with_context(|| format!("folder not found: {}", root.display()))?;
        let db_path = db
            .map(Path::to_path_buf)
            .unwrap_or_else(|| default_db(&root));
        std::fs::create_dir_all(db_path.parent().unwrap())?;
        let conn = Connection::open(&db_path)?;
        conn.busy_timeout(std::time::Duration::from_secs(30))?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON;
             PRAGMA mmap_size=268435456; PRAGMA temp_store=MEMORY;",
        )?;
        let have: Option<i64> = conn
            .query_row("SELECT value FROM meta WHERE key='schema'", [], |r| {
                r.get::<_, String>(0)
            })
            .optional()
            .unwrap_or(None)
            .and_then(|s| s.parse().ok());
        if have != Some(SCHEMA) {
            conn.execute_batch(
                "DROP TABLE IF EXISTS fts; DROP TABLE IF EXISTS idents; DROP TABLE IF EXISTS passages;
                 DROP TABLE IF EXISTS files; DROP TABLE IF EXISTS meta;",
            )?;
        }
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT);
             CREATE TABLE IF NOT EXISTS files(
               id INTEGER PRIMARY KEY, path TEXT UNIQUE NOT NULL, name_norm TEXT NOT NULL, stem_norm TEXT NOT NULL,
               kind TEXT NOT NULL, size INTEGER, mtime_ns INTEGER, sha256 TEXT,
               status TEXT NOT NULL, error TEXT, warnings TEXT NOT NULL DEFAULT '');
             CREATE INDEX IF NOT EXISTS files_name ON files(name_norm);
             CREATE INDEX IF NOT EXISTS files_stem ON files(stem_norm);
             CREATE TABLE IF NOT EXISTS passages(
               id INTEGER PRIMARY KEY, file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
               ord INTEGER NOT NULL, loc TEXT NOT NULL, text TEXT NOT NULL, unit_locs TEXT NOT NULL,
               embed TEXT NOT NULL, vkey TEXT, vec BLOB);
             CREATE INDEX IF NOT EXISTS passages_file ON passages(file_id);
             CREATE INDEX IF NOT EXISTS passages_embed ON passages(embed);
             CREATE TABLE IF NOT EXISTS idents(ident TEXT NOT NULL, passage_id INTEGER NOT NULL);
             CREATE INDEX IF NOT EXISTS idents_ident ON idents(ident);
             CREATE INDEX IF NOT EXISTS idents_passage ON idents(passage_id);
             CREATE VIRTUAL TABLE IF NOT EXISTS fts USING fts5(body, tokenize='trigram');",
        )?;
        conn.execute(
            "INSERT OR REPLACE INTO meta VALUES('schema', ?1)",
            [SCHEMA.to_string()],
        )?;
        conn.execute(
            "INSERT OR REPLACE INTO meta VALUES('root', ?1)",
            [root.to_string_lossy()],
        )?;
        Ok(Index {
            root,
            db_path,
            conn,
        })
    }

    /// Opens without writing anything, so a searcher never invalidates the indexer's read snapshot.
    /// None when the index has not been created yet or uses another schema.
    pub fn open_read(root: &Path, db_path: &Path) -> Result<Option<Index>> {
        if !db_path.exists() {
            return Ok(None);
        }
        let root = root
            .canonicalize()
            .with_context(|| format!("folder not found: {}", root.display()))?;
        let conn = Connection::open_with_flags(
            db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(std::time::Duration::from_secs(30))?;
        conn.execute_batch("PRAGMA mmap_size=268435456; PRAGMA temp_store=MEMORY;")?;
        let index = Index {
            root,
            db_path: db_path.to_path_buf(),
            conn,
        };
        Ok((index.meta("schema") == Some(SCHEMA.to_string())).then_some(index))
    }

    pub fn meta(&self, key: &str) -> Option<String> {
        self.conn
            .query_row("SELECT value FROM meta WHERE key=?1", [key], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
    }

    fn delete_passages(&self, file_id: i64) -> Result<HashMap<String, Vec<u8>>> {
        let mut reuse = HashMap::new();
        let mut st = self
            .conn
            .prepare("SELECT id, vkey, vec FROM passages WHERE file_id=?1")?;
        let rows: Vec<(i64, Option<String>, Option<Vec<u8>>)> = st
            .query_map([file_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (id, k, v) in rows {
            if let (Some(k), Some(v)) = (k, v) {
                reuse.insert(k, v);
            }
            self.conn.execute("DELETE FROM fts WHERE rowid=?1", [id])?;
            self.conn
                .execute("DELETE FROM idents WHERE passage_id=?1", [id])?;
        }
        self.conn
            .execute("DELETE FROM passages WHERE file_id=?1", [file_id])?;
        Ok(reuse)
    }

    fn insert_passage(
        &self,
        file_id: i64,
        ord: usize,
        p: &Passage,
        state: EmbedState,
        title: &str,
        reuse: &HashMap<String, Vec<u8>>,
    ) -> Result<bool> {
        let (key, vec) = if matches!(state, EmbedState::Pending | EmbedState::Deferred) {
            let k = vkey(&format!("{title}\n{}", p.text));
            let v = reuse.get(&k).cloned();
            (Some(k), v)
        } else {
            (None, None)
        };
        let reused = vec.is_some();
        let state = if reused { EmbedState::Done } else { state };
        self.conn.execute(
            "INSERT INTO passages(file_id, ord, loc, text, unit_locs, embed, vkey, vec) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![file_id, ord as i64, p.loc, p.text, p.unit_locs.join("\n"), state.as_str(), key, vec],
        )?;
        let pid = self.conn.last_insert_rowid();
        self.conn.execute(
            "INSERT INTO fts(rowid, body) VALUES(?1, ?2)",
            params![pid, norm(&p.text)],
        )?;
        for id in identifiers(&p.text) {
            self.conn.execute(
                "INSERT INTO idents(ident, passage_id) VALUES(?1, ?2)",
                params![id, pid],
            )?;
        }
        Ok(reused)
    }

    /// Persist all filenames before any extraction, retaining cached directory listings.
    pub fn scan_names(
        &mut self,
        excluded: &[PathBuf],
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<crate::scan::ScanReport> {
        self.scan_names_with(excluded, cancel, |_| {})
    }

    /// The excluded paths plus this index's own database files: an index kept inside its own
    /// search location never lists them.
    fn with_own_files(&self, excluded: &[PathBuf]) -> Vec<PathBuf> {
        let mut excluded = excluded.to_vec();
        if let (Some(dir), Some(name)) = (self.db_path.parent(), self.db_path.file_name()) {
            let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
            for suffix in ["", "-wal", "-shm", "-journal"] {
                let mut file = name.to_os_string();
                file.push(suffix);
                excluded.push(dir.join(file));
            }
        }
        excluded
    }

    /// Adds a name row for each file not in the index yet, so it is findable by name before
    /// its text is read.
    fn insert_names(
        &self,
        entries: &[crate::scan::Entry],
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<()> {
        let tx = begin_immediate(&self.conn)?;
        let mut st = self.conn.prepare_cached(
            "INSERT OR IGNORE INTO files(path,name_norm,stem_norm,kind,size,mtime_ns,sha256,status)
             VALUES(?1,?2,?3,'nameonly',?4,?5,'','pending')",
        )?;
        for entry in entries {
            crate::scan::check_cancel(cancel)?;
            let rel = entry
                .path
                .strip_prefix(&self.root)?
                .to_string_lossy()
                .replace('\\', "/");
            let name = entry.path.file_name().unwrap_or_default().to_string_lossy();
            let stem = entry.path.file_stem().unwrap_or_default().to_string_lossy();
            // The empty sha256 is what makes extraction read the file; mtime here only orders results.
            st.execute(params![
                rel,
                norm(&name),
                norm(&stem),
                entry.size as i64,
                entry.mtime as i64
            ])?;
        }
        drop(st);
        tx.commit()?;
        Ok(())
    }

    /// Brings the index up to date for these paths only, relative to the root, as a change
    /// watcher reports them. A file is read again if it changed, a directory is walked, and a
    /// path that no longer exists leaves the index with everything under it. Unlike a scan,
    /// nothing else is touched. New passages get their vectors on the next full index run.
    pub fn update_paths(
        &mut self,
        changed: &[PathBuf],
        excluded: &[PathBuf],
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<ScanStats> {
        let excluded = self.with_own_files(excluded);
        let mut entries = Vec::new();
        let mut gone = Vec::new();
        for rel in changed {
            let path = self.root.join(rel);
            if crate::scan::is_excluded(&path, &self.root, &excluded) {
                continue;
            }
            match std::fs::symlink_metadata(&path) {
                Ok(md) if md.is_dir() => {
                    entries.extend(crate::scan::walk(&path, &excluded, cancel)?.files)
                }
                Ok(md) if md.is_file() => entries.push(crate::scan::Entry {
                    path,
                    dir: false,
                    size: md.len(),
                    mtime: md
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map_or(0, |d| d.as_nanos()),
                }),
                Ok(_) => {}
                Err(_) => gone.push(rel.to_string_lossy().replace('\\', "/")),
            }
        }
        let mut stats = ScanStats::default();
        if !gone.is_empty() {
            let tx = begin_immediate(&self.conn)?;
            for rel in &gone {
                let ids = self
                    .conn
                    .prepare_cached(
                        // The path and everything under it ('0' follows '/'), by the path index.
                        "SELECT id FROM files WHERE path=?1 OR (path>=?1||'/' AND path<?1||'0')",
                    )?
                    .query_map([rel], |r| r.get::<_, i64>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                for id in ids {
                    self.delete_passages(id)?;
                    self.conn.execute("DELETE FROM files WHERE id=?1", [id])?;
                    stats.removed += 1;
                }
            }
            tx.commit()?;
        }
        if entries.is_empty() {
            return Ok(stats);
        }
        // A new folder and the files in it are reported together: read each file once.
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        entries.dedup_by(|a, b| a.path == b.path);
        self.insert_names(&entries, cancel)?;
        let read = self.read_files(&entries, false, cancel, |_| {}, |_| Ok(()))?;
        Ok(ScanStats {
            removed: stats.removed,
            ..read
        })
    }

    pub(crate) fn scan_names_with(
        &mut self,
        excluded: &[PathBuf],
        cancel: &std::sync::atomic::AtomicBool,
        mut committed: impl FnMut(usize),
    ) -> Result<crate::scan::ScanReport> {
        let root = self.root.clone();
        let excluded = self.with_own_files(excluded);
        let mut files_seen = 0;
        let report = crate::scan::walk_levels(&root, &excluded, cancel, |batch| {
            if batch.is_empty() {
                return Ok(());
            }
            self.insert_names(batch, cancel)?;
            files_seen += batch.len();
            committed(files_seen);
            Ok(())
        })?;
        // Listings were cached here before every directory was listed on each scan.
        self.conn
            .execute("DELETE FROM meta WHERE key='directories'", [])?;
        Ok(report)
    }

    /// Walk the folder and (re)extract changed files. Idempotent: a second run with no changes is a no-op.
    pub fn scan(&mut self, progress: impl FnMut(&str)) -> Result<ScanStats> {
        self.scan_with(
            &crate::config::default_excluded(),
            &std::sync::atomic::AtomicBool::new(false),
            progress,
        )
    }
    pub fn scan_with(
        &mut self,
        excluded: &[PathBuf],
        cancel: &std::sync::atomic::AtomicBool,
        mut progress: impl FnMut(&str),
    ) -> Result<ScanStats> {
        let report = self.scan_names(excluded, cancel)?;
        self.scan_report(report, cancel, &mut progress, |_| Ok(()))
    }

    pub fn scan_report(
        &mut self,
        report: crate::scan::ScanReport,
        cancel: &std::sync::atomic::AtomicBool,
        progress: impl FnMut(&str),
        batch_ready: impl FnMut(&mut Self) -> Result<()>,
    ) -> Result<ScanStats> {
        self.read_files(&report.files, true, cancel, progress, batch_ready)
    }

    /// Reads each file whose size or modified time differs from the index. With `whole`, the
    /// files are everything in the location: rows for any other path are removed, and the
    /// location-wide records are written.
    fn read_files(
        &mut self,
        files: &[crate::scan::Entry],
        whole: bool,
        cancel: &std::sync::atomic::AtomicBool,
        mut progress: impl FnMut(&str),
        mut batch_ready: impl FnMut(&mut Self) -> Result<()>,
    ) -> Result<ScanStats> {
        let t0 = Instant::now();
        let mut stats = ScanStats::default();
        let mut seen: Vec<String> = Vec::new();
        let mut known: HashMap<String, (i64, i64, i64, String)> = HashMap::new();
        {
            let mut st = self
                .conn
                .prepare("SELECT path, id, size, mtime_ns, sha256 FROM files")?;
            for r in st.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    (
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                    ),
                ))
            })? {
                let (k, v) = r?;
                known.insert(k, v);
            }
        }
        let force = self.meta("extract_version").as_deref() != Some(EXTRACT_VERSION);
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(
                std::thread::available_parallelism()
                    .map_or(1, |n| n.get().saturating_sub(1).max(1)),
            )
            .build()?;
        for entries in files.chunks(EXTRACTION_BATCH_SIZE) {
            crate::scan::check_cancel(cancel)?;
            let (send, receive) = std::sync::mpsc::channel();
            // A batch bounds extracted text in memory. Only this thread touches SQLite.
            std::thread::scope(|threads| -> Result<()> {
                let root = &self.root;
                let known = &known;
                let pool = &pool;
                threads.spawn(move || {
                    pool.scope(|scope| {
                        for entry in entries {
                            let path = &entry.path;
                            let send = send.clone();
                            let known = &known;
                            scope.spawn(move |_| {
                                let result = (|| -> Result<_> {
                                    crate::scan::check_cancel(cancel)?;
                                    let rel = path
                                        .strip_prefix(root)?
                                        .to_string_lossy()
                                        .replace('\\', "/");
                                    let old = known.get(&rel).filter(|_| !force);
                                    // The listing's size and time match the index: nothing to
                                    // open. Opening every file was most of a scan on a hard disk.
                                    let (size, mtime) = (entry.size as i64, entry.mtime as i64);
                                    if mtime != 0
                                        && old.is_some_and(|o| {
                                            o.1 == size && o.2 == mtime && !o.3.is_empty()
                                        })
                                    {
                                        return Ok(PreparedFile {
                                            size,
                                            mtime,
                                            kind: Kind::NameOnly,
                                            outcome: PreparedOutcome::Unchanged,
                                        });
                                    }
                                    let md = path.metadata()?;
                                    let mtime = md
                                        .modified()?
                                        .duration_since(UNIX_EPOCH)
                                        .map(|d| d.as_nanos() as i64)
                                        .unwrap_or(0);
                                    let size = md.len() as i64;
                                    if old.is_some_and(|o| {
                                        o.1 == size && o.2 == mtime && !o.3.is_empty()
                                    }) {
                                        return Ok(PreparedFile {
                                            size,
                                            mtime,
                                            kind: Kind::NameOnly,
                                            outcome: PreparedOutcome::Unchanged,
                                        });
                                    }
                                    let kind = content_kind(path);
                                    let sha = if kind == Kind::NameOnly {
                                        format!("name-{size}-{mtime}")
                                    } else {
                                        file_sha256(path)?
                                    };
                                    let extraction = if old.is_some_and(|o| o.3 == sha) {
                                        return Ok(PreparedFile {
                                            size,
                                            mtime,
                                            kind,
                                            outcome: PreparedOutcome::Hashed {
                                                sha,
                                                extraction: Ok(extract::Extraction {
                                                    sections: vec![],
                                                    warnings: vec![],
                                                }),
                                            },
                                        });
                                    } else if kind == Kind::NameOnly {
                                        Ok(extract::Extraction {
                                            sections: vec![],
                                            warnings: vec![],
                                        })
                                    } else {
                                        extract::extract(path, kind)
                                    };
                                    Ok(PreparedFile {
                                        size,
                                        mtime,
                                        kind,
                                        outcome: PreparedOutcome::Hashed { sha, extraction },
                                    })
                                })();
                                let _ = send.send((path, result));
                            });
                        }
                    })
                });
                let mut prepared_batch = Vec::with_capacity(entries.len());
                for (path, prepared) in receive {
                    crate::scan::check_cancel(cancel)?;
                    let rel = path
                        .strip_prefix(&self.root)?
                        .to_string_lossy()
                        .replace('\\', "/");
                    seen.push(rel.clone());
                    progress(&format!("  reading {rel}"));
                    prepared_batch.push((path, rel, prepared));
                }
                crate::scan::check_cancel(cancel)?;
                let tx = begin_immediate(&self.conn)?;
                for (path, rel, prepared) in prepared_batch {
                    crate::scan::check_cancel(cancel)?;
                    let PreparedFile {
                        size,
                        mtime,
                        kind,
                        outcome,
                    } = match prepared {
                        Ok(value) => value,
                        Err(error) => {
                            stats.errors += 1;
                            self.record_file_error(&rel, &error)?;
                            continue;
                        }
                    };
                    let old = known.get(&rel).cloned();
                    let (sha, extraction) = match outcome {
                        PreparedOutcome::Unchanged => {
                            stats.unchanged += 1;
                            continue;
                        }
                        PreparedOutcome::Hashed { sha, extraction } => (sha, extraction),
                    };
                    if let Some((id, _, _, osha)) = old.as_ref().filter(|_| !force) {
                        if *osha == sha {
                            self.conn.execute(
                                "UPDATE files SET size=?1, mtime_ns=?2 WHERE id=?3",
                                params![size, mtime, id],
                            )?;
                            stats.unchanged += 1;
                            continue;
                        }
                    }
                    let name = path.file_name().unwrap().to_string_lossy().to_string();
                    let stem = path
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_default();
                    let (status, error, warnings, passages) = match extraction {
                        Ok(ex) => {
                            let ps = chunk(&ex.sections);
                            let status = if kind == Kind::NameOnly {
                                "name-only"
                            } else if ps.is_empty() {
                                "no-text"
                            } else {
                                "ok"
                            };
                            let mut w = ex.warnings;
                            if ps.is_empty() && kind != Kind::NameOnly {
                                w.push("no text extracted; searchable by filename only".into());
                            }
                            (status, None, w, ps)
                        }
                        Err(e) if kind == Kind::NameOnly => {
                            ("name-only", Some(e.to_string()), vec![], vec![])
                        }
                        Err(e) => {
                            stats.errors += 1;
                            ("error", Some(format!("{e:#}")), vec![], vec![])
                        }
                    };
                    let kind_s = format!("{kind:?}").to_lowercase();
                    let (file_id, reuse) = match &old {
                        Some((id, ..)) => {
                            let reuse = self.delete_passages(*id)?;
                            self.conn.execute(
                        "UPDATE files SET size=?1, mtime_ns=?2, sha256=?3, status=?4, error=?5, warnings=?6, kind=?7 WHERE id=?8",
                        params![size, mtime, sha, status, error, warnings.join("\n"), kind_s, id],
                    )?;
                            stats.changed += 1;
                            (*id, reuse)
                        }
                        None => {
                            self.conn.execute(
                        "INSERT OR REPLACE INTO files(path, name_norm, stem_norm, kind, size, mtime_ns, sha256, status, error, warnings)
                         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                        params![rel, norm(&name), norm(&stem), kind_s, size, mtime, sha, status, error, warnings.join("\n")],
                    )?;
                            stats.new += 1;
                            (self.conn.last_insert_rowid(), HashMap::new())
                        }
                    };
                    let title = title_of(&rel);
                    let fname = Passage {
                        loc: "filename".into(),
                        text: rel.clone(),
                        unit_locs: vec!["filename".into()],
                    };
                    self.insert_passage(file_id, 0, &fname, EmbedState::Filename, &title, &reuse)?;
                    let mut budget = FIRST_PASS_VECTORS;
                    for (i, p) in passages.iter().enumerate() {
                        let mut state = embed_state_for(&p.text);
                        if state == EmbedState::Pending {
                            if budget == 0 {
                                state = EmbedState::Deferred;
                            } else {
                                budget -= 1;
                            }
                        }
                        stats.vectors_reused +=
                            self.insert_passage(file_id, i + 1, p, state, &title, &reuse)? as usize;
                        stats.passages_added += 1;
                    }
                }
                crate::scan::check_cancel(cancel)?;
                tx.commit()?;
                Ok(())
            })?;
            batch_ready(self)?;
        }
        crate::scan::check_cancel(cancel)?;
        if whole {
            let seen_set: std::collections::HashSet<&String> = seen.iter().collect();
            let tx = begin_immediate(&self.conn)?;
            for (rel, (id, ..)) in &known {
                crate::scan::check_cancel(cancel)?;
                if !seen_set.contains(rel) {
                    self.delete_passages(*id)?;
                    self.conn.execute("DELETE FROM files WHERE id=?1", [id])?;
                    stats.removed += 1;
                }
            }
            self.conn.execute(
                "INSERT OR REPLACE INTO meta VALUES('skipped', ?1)",
                [serde_json::to_string(&stats.skipped)?],
            )?;
            self.conn.execute(
                "INSERT OR REPLACE INTO meta VALUES('extract_version', ?1)",
                [EXTRACT_VERSION],
            )?;
            crate::scan::check_cancel(cancel)?;
            tx.commit()?;
        }
        batch_ready(self)?;
        stats.seconds = t0.elapsed().as_secs_f64();
        Ok(stats)
    }

    fn record_file_error(&self, rel: &str, error: &anyhow::Error) -> Result<()> {
        eprintln!("index {rel}: {error:#}");
        let path = Path::new(rel);
        self.conn.execute(
            "INSERT INTO files(path,name_norm,stem_norm,kind,size,mtime_ns,sha256,status,error) VALUES(?1,?2,?3,'nameonly',0,0,'','error',?4) ON CONFLICT(path) DO UPDATE SET status='error',sha256='',error=excluded.error",
            params![rel, norm(&path.file_name().unwrap_or_default().to_string_lossy()), norm(&path.file_stem().unwrap_or_default().to_string_lossy()), format!("{error:#}")],
        )?;
        Ok(())
    }

    /// Passages still waiting for a vector (`deferred` ones too with `all`).
    pub(crate) fn pending_count(&self, all: bool) -> Result<usize> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM passages WHERE embed='pending' OR (?1 AND embed='deferred')",
            [all],
            |r| r.get::<_, i64>(0),
        )? as usize)
    }

    /// The next passages to embed, newest file first then passage order.
    pub(crate) fn pending_passages(
        &self,
        all: bool,
        limit: Option<usize>,
    ) -> Result<Vec<PendingPassage>> {
        let mut st = self.conn.prepare_cached(
            "SELECT p.id, coalesce(f.mtime_ns, 0), p.ord, f.path, p.text, p.embed FROM passages p
             JOIN files f ON f.id=p.file_id
             WHERE p.embed='pending' OR (?1 AND p.embed='deferred')
             ORDER BY coalesce(f.mtime_ns, 0) DESC, p.ord, p.id LIMIT ?2",
        )?;
        let limit = limit.map_or(-1, |n| n as i64);
        let rows = st.query_map(params![all, limit], |r| {
            Ok(PendingPassage {
                id: r.get(0)?,
                mtime_ns: r.get(1)?,
                ord: r.get(2)?,
                path: r.get(3)?,
                text: r.get(4)?,
                state: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Skips passages changed during inference and rejects a batch if the index changed models.
    pub(crate) fn commit_vectors<'a>(
        &self,
        pairs: impl Iterator<Item = (&'a PendingPassage, &'a [f32])>,
        fingerprint: &str,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<usize> {
        crate::scan::check_cancel(cancel)?;
        let tx = begin_immediate(&self.conn)?;
        let current: String =
            tx.query_row("SELECT value FROM meta WHERE key='fingerprint'", [], |r| {
                r.get(0)
            })?;
        anyhow::ensure!(
            current == fingerprint,
            "the index changed embedding models during indexing"
        );
        let mut st = tx.prepare_cached(
            "UPDATE passages SET embed='done', vec=?1
             WHERE id=?2 AND text=?3 AND embed=?4 AND ord=?5
               AND file_id=(SELECT id FROM files WHERE path=?6)",
        )?;
        let mut stored = 0;
        for (p, vector) in pairs {
            stored += st.execute(params![
                embed::to_f16_bytes(vector),
                p.id,
                p.text,
                p.state,
                p.ord,
                p.path,
            ])?;
        }
        drop(st);
        crate::scan::check_cancel(cancel)?;
        tx.commit()?;
        Ok(stored)
    }

    /// Embed every pending passage (and deferred ones with `all`). Vectors from another model
    /// fingerprint are reset first. Commits every batch, so an interrupted run resumes where it stopped.
    pub fn embed_pending(
        &mut self,
        emb: &mut Embedder,
        all: bool,
        progress: impl FnMut(usize, usize),
    ) -> Result<EmbedStats> {
        self.embed_pending_cancel(
            emb,
            all,
            &std::sync::atomic::AtomicBool::new(false),
            progress,
        )
    }
    pub fn prepare_embedding(&self, emb: &Embedder) -> Result<()> {
        let tx = begin_immediate(&self.conn)?;
        let fingerprint: Option<String> = tx
            .query_row("SELECT value FROM meta WHERE key='fingerprint'", [], |r| {
                r.get(0)
            })
            .optional()?;
        if fingerprint.as_deref() != Some(emb.fingerprint.as_str()) {
            tx.execute(
                "UPDATE passages SET embed='pending', vec=NULL WHERE embed='done'",
                [],
            )?;
            tx.execute(
                "INSERT OR REPLACE INTO meta VALUES('fingerprint', ?1)",
                [&emb.fingerprint],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
    pub fn embed_pending_cancel(
        &mut self,
        emb: &mut Embedder,
        all: bool,
        cancel: &std::sync::atomic::AtomicBool,
        mut progress: impl FnMut(usize, usize),
    ) -> Result<EmbedStats> {
        let t0 = Instant::now();
        crate::scan::check_cancel(cancel)?;
        self.prepare_embedding(emb)?;
        let todo = self.pending_passages(all, None)?;
        // Newest file first, then passage order (SQLite's ORDER BY), in bounded batches.
        let mut done = 0;
        let mut embedded = 0;
        for group in todo.chunks(EMBED_BATCH) {
            crate::scan::check_cancel(cancel)?;
            let vecs = embed_group(emb, group.iter())?;
            embedded += self.commit_vectors(
                group.iter().zip(vecs.iter().map(Vec::as_slice)),
                &emb.fingerprint,
                cancel,
            )?;
            done += group.len();
            progress(done, todo.len());
        }
        let count = |s: &str| -> Result<usize> {
            Ok(self
                .conn
                .query_row("SELECT count(*) FROM passages WHERE embed=?1", [s], |r| {
                    r.get::<_, i64>(0)
                })? as usize)
        };
        Ok(EmbedStats {
            embedded_now: embedded,
            total_done: count("done")?,
            skipped_numeric: count("skip-numeric")?,
            skipped_short: count("skip-short")?,
            deferred: count("deferred")?,
            seconds: t0.elapsed().as_secs_f64(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn span_locations() {
        assert_eq!(
            span_loc("sheet 'ខែមករា' row 2", "sheet 'ខែមករា' row 4"),
            "sheet 'ខែមករា' row 2–4"
        );
        assert_eq!(span_loc("line 1", "line 25"), "line 1–25");
        assert_eq!(span_loc("page 3", "page 3"), "page 3");
        assert_eq!(
            span_loc("paragraph 2", "table 1 row 3"),
            "paragraph 2 – table 1 row 3"
        );
    }

    #[test]
    fn embeddings_can_commit_during_file_extraction() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = dir.path().join(".index.sqlite");
        std::fs::write(
            dir.path().join("existing.txt"),
            "This document describes local market trends.",
        )?;
        let mut index = Index::open(dir.path(), Some(&db))?;
        index.scan(|_| {})?;

        let writer = Index::open(dir.path(), Some(&db))?;
        writer.conn.busy_timeout(std::time::Duration::ZERO)?;
        writer
            .conn
            .execute("INSERT INTO meta VALUES('fingerprint', 'test-model')", [])?;
        let pending = writer.pending_passages(false, Some(1))?;
        let passage = pending.first().expect("one pending passage");
        let cancel = std::sync::atomic::AtomicBool::new(false);
        std::fs::write(dir.path().join("new.txt"), "Another searchable document.")?;

        let mut stored = None;
        index.scan(|progress| {
            if progress == "  reading new.txt" {
                stored = Some(writer.commit_vectors(
                    std::iter::once((passage, &[0.5; 4][..])),
                    "test-model",
                    &cancel,
                ));
            }
        })?;

        assert_eq!(stored.expect("new file reported during extraction")?, 1);
        Ok(())
    }

    #[test]
    fn stale_or_cancelled_vectors_leave_passages_pending() -> Result<()> {
        let dir = tempfile::tempdir()?;
        std::fs::write(
            dir.path().join("a.txt"),
            "This document describes local market trends.",
        )?;
        let mut index = Index::open(dir.path(), Some(&dir.path().join("index.sqlite")))?;
        index.scan(|_| {})?;
        index
            .conn
            .execute("INSERT INTO meta VALUES('fingerprint', 'test-model')", [])?;
        let mut pending = index.pending_passages(false, Some(1))?;
        let passage = pending.first_mut().expect("one pending passage");
        let vector = [0.5; 4];
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let pending_count = index.pending_count(false)?;

        let previous_text = std::mem::replace(&mut passage.text, "previous paragraph".into());
        assert_eq!(
            index.commit_vectors(
                std::iter::once((&*passage, &vector[..])),
                "test-model",
                &cancel
            )?,
            0
        );
        passage.text = previous_text;
        let batch = || std::iter::once((&*passage, &vector[..]));
        assert!(index
            .commit_vectors(batch(), "other-model", &cancel)
            .is_err());
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(index
            .commit_vectors(batch(), "test-model", &cancel)
            .unwrap_err()
            .is::<crate::scan::Cancelled>());
        assert_eq!(index.pending_count(false)?, pending_count);

        cancel.store(false, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(index.commit_vectors(batch(), "test-model", &cancel)?, 1);
        assert_eq!(index.commit_vectors(batch(), "test-model", &cancel)?, 0);
        assert_eq!(index.pending_count(false)?, pending_count - 1);
        Ok(())
    }

    #[test]
    fn chunks_repeat_head_and_respect_limit() {
        let head = Unit {
            loc: "sheet 'S' header".into(),
            text: "Sheet: S | A | B".into(),
        };
        let units: Vec<Unit> = (2..400)
            .map(|i| Unit {
                loc: format!("sheet 'S' row {i}"),
                text: format!("A: item {i} | B: {i}"),
            })
            .collect();
        let ps = chunk(&[Section {
            head: Some(head),
            units,
        }]);
        assert!(ps.len() > 1);
        for p in &ps {
            assert!(p.text.starts_with("Sheet: S | A | B\n"));
            assert!(p.text.chars().count() <= CHUNK_CHARS);
            assert_eq!(p.text.lines().count(), p.unit_locs.len());
        }
        assert_eq!(ps[0].loc.split('–').next().unwrap(), "sheet 'S' row 2");
    }
}

fn content_kind(path: &Path) -> Kind {
    if path
        .metadata()
        .map(|m| m.len() > 20 * 1024 * 1024)
        .unwrap_or(true)
    {
        return Kind::NameOnly;
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "xls" || ext == "xml" {
        use std::io::Read;
        let mut lead = [0u8; 512];
        if let Ok(mut file) = std::fs::File::open(path) {
            if let Ok(n) = file.read(&mut lead) {
                let text = String::from_utf8_lossy(&lead[..n]);
                if text.contains("urn:schemas-microsoft-com:office:spreadsheet") {
                    return Kind::Sheet;
                }
            }
        }
        return Kind::NameOnly;
    }
    if ext == "xlsm" {
        return Kind::NameOnly;
    }
    extract::kind_of(path).unwrap_or(Kind::NameOnly)
}
