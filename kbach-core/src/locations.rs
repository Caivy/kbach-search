//! Staged indexing and merged search across connected search locations.
use crate::{
    embed::Embedder,
    index::{embed_group, Index, EMBED_BATCH},
    location::{LocationId, SearchLocation},
    scan::IndexStage,
    search::{Hit, Opts, Searcher},
};
use anyhow::Result;
use rayon::prelude::*;
use serde::Serialize;
use std::{
    borrow::BorrowMut,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, mpsc::Sender},
};
#[derive(Debug, Clone, Serialize)]
pub enum MatchSource {
    Filename {
        spans: Vec<(usize, usize)>,
    },
    Text {
        location: String,
        snippet: String,
        spans: Vec<(usize, usize)>,
    },
    Meaning {
        location: String,
        passage: String,
        score: f32,
    },
}
#[derive(Debug, Clone, Serialize)]
pub struct LocationHit {
    pub location_id: LocationId,
    pub path: std::path::PathBuf,
    pub hit: Hit,
    pub match_source: MatchSource,
}
/// Every occurrence of the query or of any of its words, so a filename that matched word by word
/// shows each word highlighted.
pub fn spans(text: &str, query: &str) -> Vec<(usize, usize)> {
    let mut words: Vec<&str> = std::iter::once(query.trim())
        .chain(query.split_whitespace())
        .filter(|w| !w.is_empty())
        .collect();
    if words.is_empty() {
        return Vec::new();
    }
    words.sort_by_key(|w| std::cmp::Reverse(w.len()));
    let pattern = words
        .iter()
        .map(|w| regex::escape(w))
        .collect::<Vec<_>>()
        .join("|");
    regex::RegexBuilder::new(&pattern)
        .case_insensitive(true)
        .build()
        .map(|pattern| {
            pattern
                .find_iter(text)
                .map(|m| (m.start(), m.end()))
                .collect()
        })
        .unwrap_or_default()
}
#[test]
fn spans_cover_each_query_word() {
    let name = "Sales and Marketing Officer.png";
    let found: Vec<&str> = spans(name, "sale officer")
        .iter()
        .map(|&(a, b)| &name[a..b])
        .collect();
    assert_eq!(found, ["Sale", "Officer"]);
}
/// Map a search hit to its displayed evidence, retaining UTF-8 byte spans.
pub fn match_source(hit: &Hit, query: &str) -> MatchSource {
    if hit.is_filename_match() {
        MatchSource::Filename {
            spans: spans(
                Path::new(&hit.path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&hit.path),
                query,
            ),
        }
    } else if hit.is_keyword_match() {
        MatchSource::Text {
            location: hit.loc.clone(),
            snippet: hit.snippet.clone(),
            spans: spans(&hit.snippet, query),
        }
    } else {
        MatchSource::Meaning {
            location: hit.loc.clone(),
            passage: hit.snippet.clone(),
            score: hit.score,
        }
    }
}
pub fn search(
    locations: &[SearchLocation],
    model: &Path,
    query: &str,
    opts: Opts,
) -> Result<Vec<LocationHit>> {
    search_with_cpu(locations, model, query, opts, false)
}
pub fn search_with_cpu(
    locations: &[SearchLocation],
    model: &Path,
    query: &str,
    opts: Opts,
    force_cpu: bool,
) -> Result<Vec<LocationHit>> {
    let mut hits = LocationSearch::new(model).search(locations, force_cpu, query, opts, Err)?;
    hits.truncate(opts.top);
    Ok(hits)
}

struct OpenLocation {
    mount: PathBuf,
    root: PathBuf,
    searcher: Searcher,
}

/// Reuses read-only searchers across queries while indexes are being written.
pub struct LocationSearch {
    model: PathBuf,
    force_cpu: bool,
    open: HashMap<LocationId, OpenLocation>,
}

impl LocationSearch {
    pub fn new(model: &Path) -> Self {
        Self {
            model: model.to_path_buf(),
            force_cpu: false,
            open: HashMap::new(),
        }
    }

    /// Returns up to `opts.top` hits per location, ranked together. An unavailable index is
    /// retried next time. The caller decides whether a location error
    /// should stop the query or allow results from the remaining locations.
    pub fn search(
        &mut self,
        locations: &[SearchLocation],
        force_cpu: bool,
        query: &str,
        opts: Opts,
        on_error: impl FnMut(anyhow::Error) -> Result<()>,
    ) -> Result<Vec<LocationHit>> {
        self.run(locations, force_cpu, query, Some(opts), opts.top, on_error)
    }

    /// Like `search`, but returns only the files whose names match, up to `top`, without any
    /// document-content or meaning work.
    pub fn search_names(
        &mut self,
        locations: &[SearchLocation],
        force_cpu: bool,
        query: &str,
        top: usize,
        on_error: impl FnMut(anyhow::Error) -> Result<()>,
    ) -> Result<Vec<LocationHit>> {
        self.run(locations, force_cpu, query, None, top, on_error)
    }

    /// `opts` is `None` for a file-name-only search.
    fn run(
        &mut self,
        locations: &[SearchLocation],
        force_cpu: bool,
        query: &str,
        opts: Option<Opts>,
        top: usize,
        mut on_error: impl FnMut(anyhow::Error) -> Result<()>,
    ) -> Result<Vec<LocationHit>> {
        if self.force_cpu != force_cpu {
            self.open.clear();
            self.force_cpu = force_cpu;
        }
        self.open
            .retain(|id, _| locations.iter().any(|location| &location.id == id));
        let mut hits = Vec::new();
        for location in locations {
            if let Err(error) = self.search_location(location, query, opts, top, &mut hits) {
                on_error(error)?;
            }
        }
        hits.sort_by(|a, b| {
            a.hit
                .rank()
                .compare(&b.hit.rank())
                .then(a.path.cmp(&b.path))
        });
        Ok(hits)
    }

    fn search_location(
        &mut self,
        location: &SearchLocation,
        query: &str,
        opts: Option<Opts>,
        top: usize,
        hits: &mut Vec<LocationHit>,
    ) -> Result<()> {
        let Some(mount) = location.current_mount()? else {
            self.open.remove(&location.id);
            return Ok(());
        };
        if self
            .open
            .get(&location.id)
            .is_none_or(|open| open.mount != mount)
        {
            self.open.remove(&location.id);
            let Some(index) = Index::open_read(&mount, &location.db_path())? else {
                return Ok(());
            };
            let root = index.root.clone();
            let mut searcher = Searcher::open_keywords(index, &self.model)?;
            searcher.set_force_cpu(self.force_cpu);
            self.open.insert(
                location.id.clone(),
                OpenLocation {
                    mount,
                    root,
                    searcher,
                },
            );
        }
        if let Some(open) = self.open.get_mut(&location.id) {
            let results = match opts {
                Some(opts) => open.searcher.search(query, opts)?.0,
                None => open.searcher.search_names(query, top)?,
            };
            hits.extend(results.into_iter().map(|hit| LocationHit {
                location_id: location.id.clone(),
                path: open.root.join(&hit.path),
                match_source: match_source(&hit, query),
                hit,
            }));
        }
        Ok(())
    }
}
/// Runs on a worker thread. Cancellation is checked between files and embedding batches.
pub fn index(
    locations: &[SearchLocation],
    embedder: Option<&mut Embedder>,
    events: &Sender<(LocationId, IndexStage)>,
    cancel: &AtomicBool,
) -> Result<()> {
    index_with_embedder(locations, || embedder, events, cancel)
}

/// Publish filename batches before initializing the optional embedding model.
pub fn index_with_embedder<E: BorrowMut<Embedder> + Send>(
    locations: &[SearchLocation],
    load_embedder: impl FnOnce() -> Option<E> + Send,
    events: &Sender<(LocationId, IndexStage)>,
    cancel: &AtomicBool,
) -> Result<()> {
    std::thread::scope(|scope| {
        scope
            .spawn(move || index_worker(locations, load_embedder, events, cancel))
            .join()
            .map_err(|_| anyhow::anyhow!("indexing worker panicked"))?
    })
}
fn index_worker<E: BorrowMut<Embedder> + Send>(
    locations: &[SearchLocation],
    load_embedder: impl FnOnce() -> Option<E> + Send,
    events: &Sender<(LocationId, IndexStage)>,
    cancel: &AtomicBool,
) -> Result<()> {
    let discover = |location: &SearchLocation| -> Result<_> {
        let Some(mut index) = location.open()? else {
            let _ = events.send((location.id.clone(), IndexStage::Ready));
            return Ok(None);
        };
        let report = index.scan_names_with(&location.excluded, cancel, |files_seen| {
            let _ = events.send((location.id.clone(), IndexStage::Scanning { files_seen }));
        })?;
        Ok(Some((index, Some(report))))
    };
    let mut unique_paths = HashSet::new();
    let independent = locations
        .iter()
        .all(|loc| unique_paths.insert(loc.db_path()));
    // Each location has its own SQLite file. Keep one writer at a time if a config shares a database.
    let discovered = if independent {
        locations
            .par_iter()
            .map(discover)
            .collect::<Result<Vec<_>>>()
    } else {
        locations.iter().map(discover).collect::<Result<Vec<_>>>()
    }?;
    let mut indexes: Vec<_> = locations
        .iter()
        .zip(discovered)
        .filter_map(|(location, result)| result.map(|(index, report)| (location, index, report)))
        .collect();
    if indexes.is_empty() {
        return Ok(());
    }
    std::thread::scope(|scope| -> Result<()> {
        let (wake, updates) = std::sync::mpsc::channel();
        let embedding = scope.spawn(move || -> Result<()> {
            crate::scan::check_cancel(cancel)?;
            lower_priority();
            let Some(mut embedder) = load_embedder() else {
                return Ok(());
            };
            let emb: &mut Embedder = embedder.borrow_mut();
            crate::scan::check_cancel(cancel)?;
            let mut connections = Vec::new();
            for location in locations {
                if let Some(index) = location.open()? {
                    index.prepare_embedding(emb)?;
                    connections.push((location, index));
                }
            }
            let mut completed = vec![0usize; connections.len()];
            let mut totals = vec![0usize; connections.len()];
            // Pull a bounded newest-first window from SQL so each round costs the window, not the drive.
            const WINDOW: usize = 512;
            loop {
                crate::scan::check_cancel(cancel)?;
                let mut queue = Vec::new();
                for (i, (_, index)) in connections.iter().enumerate() {
                    let pending = index.pending_count(false)?;
                    totals[i] = totals[i].max(completed[i] + pending);
                    for passage in index.pending_passages(false, Some(WINDOW))? {
                        queue.push((i, passage));
                    }
                }
                if queue.is_empty() {
                    match updates.recv_timeout(std::time::Duration::from_millis(100)) {
                        Ok(()) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
                queue.sort_by_key(|(i, p)| (std::cmp::Reverse(p.mtime_ns), p.ord, *i, p.id));
                queue.truncate(WINDOW);
                for batch in queue.chunks(EMBED_BATCH) {
                    crate::scan::check_cancel(cancel)?;
                    let vectors = embed_group(emb, batch.iter().map(|(_, p)| p))?;
                    for (i, (location, index)) in connections.iter().enumerate() {
                        let mut rows = batch
                            .iter()
                            .zip(&vectors)
                            .filter(|((location, _), _)| *location == i)
                            .map(|((_, passage), vector)| (passage, vector.as_slice()))
                            .peekable();
                        if rows.peek().is_none() {
                            continue;
                        }
                        completed[i] += index.commit_vectors(rows, &emb.fingerprint, cancel)?;
                        let _ = events.send((
                            location.id.clone(),
                            IndexStage::Embedding {
                                done: completed[i],
                                total: totals[i],
                            },
                        ));
                    }
                }
            }
            Ok(())
        });
        let extraction = (|| -> Result<()> {
            for (location, index, report) in &mut indexes {
                let report = report.take().unwrap();
                let total = report.files.len();
                let mut done = 0;
                let _ = events.send((location.id.clone(), IndexStage::Extracting { done, total }));
                index.scan_report(
                    report,
                    cancel,
                    |_| {
                        done += 1;
                        let _ = events
                            .send((location.id.clone(), IndexStage::Extracting { done, total }));
                    },
                    |_| {
                        let _ = wake.send(());
                        Ok(())
                    },
                )?;
            }
            Ok(())
        })();
        drop(wake);
        let embedding = embedding
            .join()
            .map_err(|_| anyhow::anyhow!("embedding worker panicked"))?;
        extraction?;
        embedding?;
        Ok(())
    })?;
    for (location, _, _) in indexes {
        let _ = events.send((location.id.clone(), IndexStage::Ready));
    }
    Ok(())
}
fn lower_priority() {
    #[cfg(target_os = "linux")]
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, 0, 10);
    }
    #[cfg(windows)]
    unsafe {
        let _ = windows::Win32::System::Threading::SetThreadPriority(
            windows::Win32::System::Threading::GetCurrentThread(),
            windows::Win32::System::Threading::THREAD_PRIORITY_BELOW_NORMAL,
        );
    }
}
