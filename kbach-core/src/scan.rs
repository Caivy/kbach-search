//! Parallel directory enumeration; cached listings avoid rereading unchanged directories.
use anyhow::Result;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::UNIX_EPOCH,
};
/// Cooperative cancellation, distinct from an indexing failure.
#[derive(Debug)]
pub struct Cancelled;
impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("indexing cancelled")
    }
}
impl std::error::Error for Cancelled {}
/// Returns a typed cancellation error when cancellation has been requested.
pub fn check_cancel(cancel: &AtomicBool) -> std::result::Result<(), Cancelled> {
    if cancel.load(Ordering::Relaxed) {
        return Err(Cancelled);
    }
    Ok(())
}
#[derive(Debug, Clone, Serialize)]
pub enum IndexStage {
    Idle,
    Scanning { files_seen: usize },
    Extracting { done: usize, total: usize },
    Embedding { done: usize, total: usize },
    Ready,
}
/// Bump when what a listing keeps changes (such as `DOCUMENT_EXTENSIONS`); older caches are dropped.
const CACHE_VERSION: u32 = 2;
#[derive(Default, Serialize, Deserialize)]
pub struct DirectoryCache {
    #[serde(default)]
    version: u32,
    dirs: BTreeMap<PathBuf, Listing>,
}
#[derive(Clone, Serialize, Deserialize)]
struct Listing {
    mtime: u128,
    children: Vec<Entry>,
}
/// A directory child as the listing reported it, so walking needs no extra call per file.
#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    pub path: PathBuf,
    pub dir: bool,
    pub size: u64,
    pub mtime: u128,
}
#[derive(Default)]
pub struct ScanReport {
    pub files: Vec<PathBuf>,
    pub directories_read: usize,
    pub directories_reused: usize,
}
fn mtime(md: &std::fs::Metadata) -> u128 {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos())
}
fn is_document(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        crate::config::DOCUMENT_EXTENSIONS
            .iter()
            .any(|d| d.eq_ignore_ascii_case(e))
    })
}
/// Lists a directory's subdirectories and document files. Hidden and system entries are left out.
/// On Windows the entry metadata comes with the listing; elsewhere only documents are stat'ed.
fn list(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir)?.flatten() {
        let Ok(kind) = e.file_type() else { continue };
        let path = e.path();
        let dir = kind.is_dir();
        if !(dir || kind.is_file() && is_document(&path)) {
            continue;
        }
        #[cfg(windows)]
        let (md, hidden) = {
            use std::os::windows::fs::MetadataExt;
            let Ok(md) = e.metadata() else { continue };
            let hidden = md.file_attributes() & 6 != 0;
            (md, hidden)
        };
        #[cfg(not(windows))]
        let hidden = e.file_name().to_string_lossy().starts_with('.');
        if hidden {
            continue;
        }
        let (size, mtime) = if dir {
            (0, 0)
        } else {
            #[cfg(not(windows))]
            let Ok(md) = e.metadata() else {
                continue;
            };
            (md.len(), mtime(&md))
        };
        out.push(Entry {
            path,
            dir,
            size,
            mtime,
        });
    }
    Ok(out)
}
impl DirectoryCache {
    pub fn walk(
        &mut self,
        root: &Path,
        excluded: &[PathBuf],
        cancel: &AtomicBool,
    ) -> Result<ScanReport> {
        self.walk_levels(root, excluded, cancel, |_| Ok(()))
    }
    /// Breadth-first walk; `found` receives document files in batches within each level,
    /// so one wide level does not hold up publication of the first filenames.
    pub fn walk_levels(
        &mut self,
        root: &Path,
        excluded: &[PathBuf],
        cancel: &AtomicBool,
        mut found: impl FnMut(&[Entry]) -> Result<()>,
    ) -> Result<ScanReport> {
        if self.version != CACHE_VERSION {
            self.dirs.clear();
            self.version = CACHE_VERSION;
        }
        let mut report = ScanReport::default();
        let mut files: Vec<Entry> = Vec::new();
        let mut frontier = vec![root.to_path_buf()];
        let mut next_cache = BTreeMap::new();
        while !frontier.is_empty() {
            const DIRECTORY_BATCH: usize = 128;
            let level = std::mem::take(&mut frontier);
            for directories in level.chunks(DIRECTORY_BATCH) {
                check_cancel(cancel)?;
                let listings: Vec<_> = directories
                    .par_iter()
                    .map(|dir| -> Result<_> {
                        let mtime = mtime(&dir.metadata()?);
                        let cached = self.dirs.get(dir).filter(|l| l.mtime == mtime);
                        let listing = if let Some(l) = cached {
                            l.clone()
                        } else {
                            Listing {
                                mtime,
                                children: list(dir)?,
                            }
                        };
                        Ok((dir.clone(), listing, cached.is_some()))
                    })
                    .collect();
                let batch_start = files.len();
                for item in listings {
                    // Unreadable directories are omitted, never followed through symlinks.
                    let Ok((dir, listing, reused)) = item else {
                        continue;
                    };
                    if reused {
                        report.directories_reused += 1;
                    } else {
                        report.directories_read += 1;
                    }
                    for child in &listing.children {
                        let path = &child.path;
                        if excluded.iter().any(|p| {
                            if p.is_absolute() {
                                path.starts_with(p)
                            } else {
                                path.strip_prefix(root).unwrap_or(path).starts_with(p)
                                    || path.file_name() == Some(p.as_os_str())
                            }
                        }) {
                            continue;
                        }
                        if child.dir {
                            frontier.push(path.clone());
                        } else {
                            files.push(child.clone());
                        }
                    }
                    next_cache.insert(dir, listing);
                }
                found(&files[batch_start..])?;
            }
        }
        self.dirs = next_cache;
        files.sort_by_key(|f| std::cmp::Reverse(f.mtime));
        report.files = files.into_iter().map(|f| f.path).collect();
        Ok(report)
    }
}
