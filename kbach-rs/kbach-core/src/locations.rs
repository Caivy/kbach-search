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
fn spans(text: &str, query: &str) -> Vec<(usize, usize)> {
    if query.is_empty() {
        return Vec::new();
    }
    regex::RegexBuilder::new(&regex::escape(query))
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
        let Some(index) = location.open()? else {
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
    mut embedder: Option<&mut Embedder>,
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
    for (location, index, report) in &mut indexes {
        let report = report.take().unwrap();
        let total = report.files.len();
        let _ = events.send((
            location.id.clone(),
            IndexStage::Extracting { done: 0, total },
        ));
        let mut done = 0;
        index.scan_report(
            report,
            cancel,
            |_| {
                done += 1;
                let _ = events.send((location.id.clone(), IndexStage::Extracting { done, total }));
            },
            |index| {
                if let Some(emb) = embedder.as_mut() {
                    index.embed_pending_cancel(emb, false, cancel, |_, _| {})?;
                }
                Ok(())
            },
        )?;
        let _ = events.send((
            location.id.clone(),
            IndexStage::Extracting { done: total, total },
        ));
    }
    if let Some(emb) = embedder.as_mut() {
        lower_priority();
        let mut queue = Vec::new();

        for (i, (_, index, _)) in indexes.iter().enumerate() {
            index.prepare_embedding(emb)?;
            let mut stmt = index.conn.prepare("SELECT p.id,f.mtime_ns,p.ord,f.path,p.text FROM passages p JOIN files f ON f.id=p.file_id WHERE p.embed='pending'")?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })?;
            for row in rows {
                let (pid, mtime, ord, path, text) = row?;
                let name = Path::new(&path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&path);
                queue.push((
                    mtime,
                    ord,
                    i,
                    pid,
                    emb.spec
                        .doc_prompt(name, &text, ord == 0, emb.include_filename),
                ));
            }
        }
        queue.sort_by_key(|(mtime, ord, i, pid, _)| (std::cmp::Reverse(*mtime), *ord, *i, *pid));
        for batch in queue.chunks(64) {
            anyhow::ensure!(
                !cancel.load(std::sync::atomic::Ordering::Relaxed),
                "indexing cancelled"
            );
            let vectors = emb.embed(&batch.iter().map(|r| r.4.clone()).collect::<Vec<_>>())?;
            for (i, (location, index, _)) in indexes.iter_mut().enumerate() {
                let tx = index.conn.unchecked_transaction()?;
                for (row, vector) in batch.iter().zip(&vectors).filter(|(row, _)| row.2 == i) {
                    index.conn.execute(
                        "UPDATE passages SET embed='done',vec=?1 WHERE id=?2",
                        rusqlite::params![crate::embed::to_f16_bytes(vector), row.3],
                    )?;
                }
                tx.commit()?;
                let (done, total) = index.conn.query_row(
                    "SELECT count(CASE WHEN NOT EXISTS (SELECT 1 FROM passages pending WHERE pending.file_id=f.id AND pending.embed!='done') THEN 1 END),count(*) FROM files f WHERE EXISTS (SELECT 1 FROM passages p WHERE p.file_id=f.id)", [],
                    |r| Ok((r.get::<_, i64>(0)? as usize, r.get::<_, i64>(1)? as usize)))?;
                let _ = events.send((location.id.clone(), IndexStage::Embedding { done, total }));
            }
        }
    }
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
