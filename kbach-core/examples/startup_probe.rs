//! Measures how soon the launcher's search loop finds files while indexing runs, how long each query
//! takes, and whether search panics (which would leave the launcher with nothing searchable). Usage: `cargo run --release -p kbach-core --example startup_probe -- <dir> [files]`.
//! The tree is generated once under <dir>/tree; the index lives under <dir>/cache.
use kbach_core::{
    location::SearchLocation,
    locations,
    search::{Opts, Rank, Searcher},
};
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

fn build_tree(root: &Path, files: usize) -> std::io::Result<()> {
    if root.exists() {
        return Ok(());
    }
    let words = [
        "invoice",
        "report",
        "sale",
        "officer",
        "budget",
        "ការលក់",
        "របាយការណ៍",
        "contract",
        "poster",
        "promotion",
    ];
    for i in 0..files {
        let dir = root.join(format!("d{}/e{}/f{}", i % 37, i % 11, i % 7));
        std::fs::create_dir_all(&dir)?;
        let w = words[i % words.len()];
        // Mostly non-documents, as on a real drive; a third are documents with text.
        match i % 3 {
            0 => std::fs::write(
                dir.join(format!("{w} note {i}.txt")),
                format!(
                    "{w} line about item {i} and {} details\n",
                    words[(i / 7) % words.len()]
                )
                .repeat(20),
            )?,
            1 => std::fs::write(dir.join(format!("lib{i}.dll")), b"MZ")?,
            _ => std::fs::write(dir.join(format!("cache{i}.log")), format!("log {i}"))?,
        }
    }
    std::fs::write(root.join("d1/Sales and Marketing Officer.png"), b"png")?;
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let base = Path::new(args.get(1).map(String::as_str).unwrap_or("probe"));
    let files: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(60_000);
    let fresh = args.iter().any(|a| a == "--fresh");
    let tree = base.join("tree");
    std::fs::create_dir_all(base)?;
    let t = Instant::now();
    build_tree(&tree, files)?;
    eprintln!("tree ready in {:.1}s", t.elapsed().as_secs_f64());
    std::env::set_var("KBACH_RS_CACHE", base.join("cache"));
    if fresh {
        let _ = std::fs::remove_dir_all(base.join("cache"));
    }
    let location = SearchLocation::folder(&tree)?;
    let start = Instant::now();
    let cancel = AtomicBool::new(false);
    let done = AtomicBool::new(false);
    std::thread::scope(|s| -> anyhow::Result<()> {
        s.spawn(|| {
            let (tx, rx) = std::sync::mpsc::channel();
            let drain = std::thread::spawn(move || rx.into_iter().count());
            let r = locations::index(std::slice::from_ref(&location), None, &tx, &cancel);
            drop(tx);
            drain.join().ok();
            eprintln!(
                "[{:>6.2}s] indexing finished: {:?}",
                start.elapsed().as_secs_f64(),
                r.err()
            );
            done.store(true, Ordering::Relaxed);
        });
        let model = Path::new("unused");
        let mut searcher: Option<Searcher> = None;
        let mut first_hit = None;
        let mut first_two_word = None;
        let mut lat = Vec::new();
        while !done.load(Ordering::Relaxed) || lat.len() < 3 {
            std::thread::sleep(Duration::from_millis(100));
            let q0 = Instant::now();
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                || -> anyhow::Result<(usize, usize)> {
                    // As the launcher does: open read-only once the index exists, then search (which refreshes).
                    if searcher.is_none() {
                        if let Some(index) = location.open_read()? {
                            searcher = Some(Searcher::open(index, model)?);
                        }
                    }
                    let Some(s) = searcher.as_mut() else {
                        return Ok((0, 0));
                    };
                    let o = Opts {
                        meaning: false,
                        rank: Rank::Digup,
                        top: 50,
                        gate: 1.5,
                    };
                    let a = s.search("invoice", o)?.0.len();
                    let b = s
                        .search("sale officer", o)?
                        .0
                        .iter()
                        .filter(|h| h.path.ends_with("Sales and Marketing Officer.png"))
                        .count();
                    Ok((a, b))
                },
            ));
            let ms = q0.elapsed().as_secs_f64() * 1e3;
            match result {
                Ok(Ok((a, b))) => {
                    lat.push(ms);
                    if a > 0 && first_hit.is_none() {
                        first_hit = Some(start.elapsed().as_secs_f64());
                        eprintln!(
                            "[{:>6.2}s] first 'invoice' results ({a})",
                            start.elapsed().as_secs_f64()
                        );
                    }
                    if b > 0 && first_two_word.is_none() {
                        first_two_word = Some(start.elapsed().as_secs_f64());
                        eprintln!(
                            "[{:>6.2}s] 'sale officer' finds Sales and Marketing Officer.png",
                            start.elapsed().as_secs_f64()
                        );
                    }
                }
                Ok(Err(e)) => eprintln!(
                    "[{:>6.2}s] search error: {e:#}",
                    start.elapsed().as_secs_f64()
                ),
                Err(_) => {
                    eprintln!("[{:>6.2}s] SEARCH THREAD PANICKED (the launcher's search thread would now be dead)", start.elapsed().as_secs_f64());
                    searcher = None;
                }
            }
        }
        lat.sort_by(f64::total_cmp);
        let p = |q: f64| lat[((lat.len() - 1) as f64 * q) as usize];
        println!(
            "files={files} first_hit={first_hit:?}s two_word_filename={first_two_word:?}s queries={} p50={:.0}ms p95={:.0}ms max={:.0}ms",
            lat.len(), p(0.5), p(0.95), p(1.0)
        );
        Ok(())
    })
}
