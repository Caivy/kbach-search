//! Staged indexing and merged search across connected search locations.
use crate::{
    embed::Embedder,
    location::{LocationId, SearchLocation},
    scan::IndexStage,
    search::{Hit, Opts, Searcher},
};
use anyhow::Result;
use serde::Serialize;
use std::{
    path::Path,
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
    if hit.reason.contains("filename") || hit.loc == "filename" {
        MatchSource::Filename {
            spans: spans(
                Path::new(&hit.path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&hit.path),
                query,
            ),
        }
    } else if hit.tier > 0 {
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
    let mut out = Vec::new();
    for location in locations {
        let Some(index) = location.open_read()? else {
            continue;
        };
        let root = index.root.clone();
        let mut searcher = Searcher::open(index, model)?;
        searcher.set_force_cpu(force_cpu);
        let (hits, _) = searcher.search(query, opts)?;
        for hit in hits {
            let match_source = match_source(&hit, query);
            out.push(LocationHit {
                location_id: location.id.clone(),
                path: root.join(&hit.path),
                hit,
                match_source,
            });
        }
    }
    out.sort_by(|a, b| {
        b.hit
            .tier
            .cmp(&a.hit.tier)
            .then(b.hit.score.total_cmp(&a.hit.score))
            .then(a.path.cmp(&b.path))
    });
    out.truncate(opts.top);
    Ok(out)
}
/// Runs on a worker thread. Cancellation is checked between files and embedding batches.
pub fn index(
    locations: &[SearchLocation],
    embedder: Option<&mut Embedder>,
    events: &Sender<(LocationId, IndexStage)>,
    cancel: &AtomicBool,
) -> Result<()> {
    std::thread::scope(|scope| {
        scope
            .spawn(move || index_worker(locations, embedder, events, cancel))
            .join()
            .map_err(|_| anyhow::anyhow!("indexing worker panicked"))?
    })
}
fn index_worker(
    locations: &[SearchLocation],
    embedder: Option<&mut Embedder>,
    events: &Sender<(LocationId, IndexStage)>,
    cancel: &AtomicBool,
) -> Result<()> {
    let mut indexes = Vec::new();
    for location in locations {
        let Some(mut index) = location.open()? else {
            continue;
        };
        let report = index.scan_names(&location.excluded, cancel)?;
        let _ = events.send((
            location.id.clone(),
            IndexStage::Scanning {
                files_seen: report.files.len(),
            },
        ));
        indexes.push((location, index, Some(report)));
    }
    std::thread::scope(|scope| -> Result<()> {
        let (wake, updates) = std::sync::mpsc::channel();
        let embedding = scope.spawn(move || -> Result<()> {
            let Some(emb) = embedder else { return Ok(()); };
            lower_priority();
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
            const WINDOW: i64 = 512;
            const BATCH: usize = 64;
            loop {
                crate::scan::check_cancel(cancel)?;
                let mut queue = Vec::new();
                for (i, (_, index)) in connections.iter().enumerate() {
                    let pending: i64 = index.conn.query_row(
                        "SELECT COUNT(*) FROM passages WHERE embed='pending'",
                        [],
                        |r| r.get(0),
                    )?;
                    totals[i] = totals[i].max(completed[i] + pending as usize);
                    let mut stmt = index.conn.prepare(
                        "SELECT p.id,f.mtime_ns,p.ord,f.path,p.text FROM passages p JOIN files f ON f.id=p.file_id
                         WHERE p.embed='pending' ORDER BY f.mtime_ns DESC, p.ord, p.id LIMIT ?1",
                    )?;
                    let rows = stmt.query_map([WINDOW], |r| {
                        Ok((r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, i, r.get::<_, i64>(0)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?))
                    })?;
                    for row in rows {
                        queue.push(row?);
                    }
                }
                if queue.is_empty() {
                    match updates.recv_timeout(std::time::Duration::from_millis(100)) {
                        Ok(()) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
                queue.sort_by_key(|r| (std::cmp::Reverse(r.0), r.1, r.2, r.3));
                queue.truncate(WINDOW as usize);
                for batch in queue.chunks(BATCH) {
                    crate::scan::check_cancel(cancel)?;
                    let inputs = batch
                        .iter()
                        .map(|(_, ord, _, _, path, text)| {
                            let name = Path::new(path).file_name().and_then(|n| n.to_str()).unwrap_or(path);
                            emb.spec.doc_prompt(name, text, *ord == 0, emb.include_filename)
                        })
                        .collect::<Vec<_>>();
                    let vectors = emb.embed(&inputs)?;
                    crate::scan::check_cancel(cancel)?;
                    for (i, (location, index)) in connections.iter().enumerate() {
                        let rows = batch.iter().zip(&vectors).filter(|(r, _)| r.2 == i).collect::<Vec<_>>();
                        if rows.is_empty() {
                            continue;
                        }
                        let tx = index.conn.unchecked_transaction()?;
                        let mut added = 0;
                        for (row, vector) in rows {
                            added += index.conn.execute(
                                "UPDATE passages SET embed='done',vec=?1 WHERE id=?2 AND text=?3 AND embed='pending'",
                                rusqlite::params![crate::embed::to_f16_bytes(vector), row.3, row.5],
                            )?;
                        }
                        crate::scan::check_cancel(cancel)?;
                        tx.commit()?;
                        completed[i] += added;
                        let _ = events.send((location.id.clone(), IndexStage::Embedding { done: completed[i], total: totals[i] }));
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
