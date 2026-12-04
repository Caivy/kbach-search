//! Parallel directory enumeration. Each listing carries its files' size and modified time, so
//! finding what changed needs no call per file.
use anyhow::Result;
use rayon::prelude::*;
use serde::Serialize;
use std::{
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
/// A directory child as its directory's listing reported it: on Windows the size and modified
/// time come with the listing, so no file is opened to read them. `size` and `mtime` are 0 for a
/// directory, and for an entry made from a bare path, which never matches the index and so is
/// always read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub dir: bool,
    pub size: u64,
    pub mtime: u128,
}
impl From<PathBuf> for Entry {
    fn from(path: PathBuf) -> Self {
        Entry {
            path,
            dir: false,
            size: 0,
            mtime: 0,
        }
    }
}
#[derive(Default)]
pub struct ScanReport {
    /// Every file found, newest first.
    pub files: Vec<Entry>,
}
fn mtime(md: &std::fs::Metadata) -> u128 {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos())
}
/// Lists a directory's subdirectories and files: every file is findable by name, and extraction
/// decides which ones have readable content. Hidden and system entries are left out.
/// On Windows the entry metadata comes with the listing.
fn list(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir)?.flatten() {
        let Ok(kind) = e.file_type() else { continue };
        let path = e.path();
        let dir = kind.is_dir();
        if !(dir || kind.is_file()) {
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
/// Whether the walk skips this path itself: an absolute excluded path and everything under it,
/// or a relative one matched from the root (`Program Files`) or by name anywhere (`node_modules`).
/// Paths under a skipped directory are never reached by the walk, so check every ancestor too
/// when the path did not come from a walk.
pub fn is_excluded(path: &Path, root: &Path, excluded: &[PathBuf]) -> bool {
    excluded.iter().any(|p| {
        if p.is_absolute() {
            path.starts_with(p)
        } else {
            path.strip_prefix(root).unwrap_or(path).starts_with(p)
                || path.file_name() == Some(p.as_os_str())
        }
    })
}
pub fn walk(root: &Path, excluded: &[PathBuf], cancel: &AtomicBool) -> Result<ScanReport> {
    walk_levels(root, excluded, cancel, |_| Ok(()))
}
/// Breadth-first walk that lists every directory; `found` receives files in batches within
/// each level, so one wide level does not hold up publication of the first filenames.
pub fn walk_levels(
    root: &Path,
    excluded: &[PathBuf],
    cancel: &AtomicBool,
    mut found: impl FnMut(&[Entry]) -> Result<()>,
) -> Result<ScanReport> {
    let mut files: Vec<Entry> = Vec::new();
    let mut frontier = vec![root.to_path_buf()];
    while !frontier.is_empty() {
        const DIRECTORY_BATCH: usize = 128;
        let level = std::mem::take(&mut frontier);
        for directories in level.chunks(DIRECTORY_BATCH) {
            check_cancel(cancel)?;
            let listings: Vec<_> = directories.par_iter().map(|dir| list(dir)).collect();
            let batch_start = files.len();
            // Unreadable directories are omitted, never followed through symlinks.
            for children in listings.into_iter().flatten() {
                for child in children {
                    if is_excluded(&child.path, root, excluded) {
                        continue;
                    }
                    if child.dir {
                        frontier.push(child.path);
                    } else {
                        files.push(child);
                    }
                }
            }
            found(&files[batch_start..])?;
        }
    }
    files.sort_by_key(|f| std::cmp::Reverse(f.mtime));
    Ok(ScanReport { files })
}
