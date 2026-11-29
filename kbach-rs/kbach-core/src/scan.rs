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
#[derive(Default, Serialize, Deserialize)]
pub struct DirectoryCache {
    dirs: BTreeMap<PathBuf, Listing>,
}
#[derive(Clone, Serialize, Deserialize)]
struct Listing {
    mtime: u128,
    children: Vec<PathBuf>,
}
#[derive(Default)]
pub struct ScanReport {
    pub files: Vec<PathBuf>,
    pub directories_read: usize,
    pub directories_reused: usize,
}
fn hidden(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        path.symlink_metadata()
            .map(|m| m.file_attributes() & 6 != 0)
            .unwrap_or(true)
    }
    #[cfg(not(windows))]
    {
        path.file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with('.'))
    }
}
impl DirectoryCache {
    pub fn walk(
        &mut self,
        root: &Path,
        excluded: &[PathBuf],
        cancel: &AtomicBool,
    ) -> Result<ScanReport> {
        let mut report = ScanReport::default();
        let mut frontier = vec![root.to_path_buf()];
        let mut next_cache = BTreeMap::new();
        while !frontier.is_empty() {
            check_cancel(cancel)?;
            let listings: Vec<_> = frontier
                .par_iter()
                .map(|dir| -> Result<_> {
                    let md = dir.metadata()?;
                    let mtime = md.modified()?.duration_since(UNIX_EPOCH)?.as_nanos();
                    let cached = self.dirs.get(dir).filter(|l| l.mtime == mtime);
                    let listing = if let Some(l) = cached {
                        l.clone()
                    } else {
                        let children = std::fs::read_dir(dir)?
                            .filter_map(|e| e.ok().map(|e| e.path()))
                            .collect();
                        Listing { mtime, children }
                    };
                    Ok((dir.clone(), listing, cached.is_some()))
                })
                .collect();
            frontier.clear();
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
                for path in &listing.children {
                    if hidden(path)
                        || excluded.iter().any(|p| {
                            if p.is_absolute() {
                                path.starts_with(p)
                            } else {
                                path.strip_prefix(root).unwrap_or(path).starts_with(p)
                                    || path.file_name() == Some(p.as_os_str())
                            }
                        })
                    {
                        continue;
                    }
                    let Ok(md) = path.symlink_metadata() else {
                        continue;
                    };
                    if md.is_dir() {
                        frontier.push(path.clone());
                    } else if md.is_file() {
                        report.files.push(path.clone());
                    }
                }
                next_cache.insert(dir, listing);
            }
        }
        self.dirs = next_cache;
        report
            .files
            .sort_by_key(|p| std::cmp::Reverse(p.metadata().and_then(|m| m.modified()).ok()));
        Ok(report)
    }
}
