use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::Result;
use clap::{Parser, Subcommand};
use kbach_core::embed::{model_spec, Embedder, DEFAULT_MODEL_ID};
use kbach_core::eval;
use kbach_core::index::Index;
use kbach_core::search::{Opts, Rank, Searcher, DEFAULT_GATE};
mod live;

#[derive(Parser)]
#[command(
    name = "kbach-rs",
    about = "Local Khmer/English document search (Rust MVP)"
)]
struct Cli {
    /// Index database (default ~/.cache/kbach-rs/<hash-of-folder>/index.sqlite; base dir: KBACH_RS_CACHE)
    #[arg(long, global = true)]
    db: Option<PathBuf>,
    /// ONNX model path (or KBACH_MODEL); use --model-id to select its contract
    #[arg(long, global = true)]
    model: Option<PathBuf>,
    #[arg(long, global = true, default_value = DEFAULT_MODEL_ID)]
    model_id: String,
    /// Evaluation control: omit filenames from meaning documents.
    #[arg(long, global = true)]
    without_filename: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(clap::Args, Clone, Copy)]
struct SearchArgs {
    /// Keyword results only (no embedding model)
    #[arg(long)]
    no_meaning: bool,
    #[arg(long, value_enum, default_value_t = Rank::Digup)]
    rank: Rank,
    /// Meaning z-score gate (DigUp uses 2.0; the Python MVP calibrated 1.5 on the demo)
    #[arg(long, default_value_t = DEFAULT_GATE)]
    gate: f32,
    #[arg(long, default_value_t = 10)]
    top: usize,
}

impl SearchArgs {
    fn opts(&self) -> Opts {
        Opts {
            meaning: !self.no_meaning,
            rank: self.rank,
            top: self.top,
            gate: self.gate,
        }
    }
}

#[derive(Subcommand)]
enum Cmd {
    /// Measure parallel filename scan over one million Khmer/English filenames.
    BenchNames,
    /// Index all search locations from config.toml.
    IndexLocations {
        #[arg(long)]
        no_embed: bool,
    },
    /// Search all connected search locations from config.toml.
    SearchLocations {
        query: String,
        #[command(flatten)]
        args: SearchArgs,
    },
    /// Scan + extract changed files, then embed new passages
    Index {
        folder: PathBuf,
        /// Skip embeddings (keyword search only until the next full index)
        #[arg(long)]
        no_embed: bool,
        /// Also embed passages beyond the first-pass budget of 40 vectors per file
        #[arg(long)]
        all_vectors: bool,
    },
    /// One-shot search (opens the index and, for meaning, loads the model)
    Search {
        folder: PathBuf,
        query: String,
        #[command(flatten)]
        args: SearchArgs,
        #[arg(long)]
        json: bool,
    },
    /// Per-file status / error report from the index
    Report { folder: PathBuf },
    /// Dump extracted passages with locations
    Extract { folder: PathBuf },
    /// Labeled retrieval eval (eval/demo_eval.json, the Python MVP's queries) over the demo corpus
    Eval {
        folder: PathBuf,
        #[arg(long, default_value_t = DEFAULT_GATE)]
        gate: f32,
        #[arg(long)]
        verbose: bool,
        /// Alternative labeled-query file (same JSON shape)
        #[arg(long)]
        queries: Option<PathBuf>,
    },
    /// Extraction checks from the Python MVP, independent of search
    EvalExtract {
        folder: PathBuf,
        #[arg(long)]
        queries: Option<PathBuf>,
    },
    /// Resident JSON-lines service on stdin/stdout: {"q": "...", "meaning": false} -> results + latency
    Serve {
        folder: PathBuf,
        #[command(flatten)]
        args: SearchArgs,
        /// Load the model at startup instead of on the first meaning query
        #[arg(long)]
        preload: bool,
    },
    /// Interactive search-as-you-type: keyword results per keystroke, meaning added on pause or Enter
    Live {
        folder: PathBuf,
        #[command(flatten)]
        args: SearchArgs,
        /// Pause (ms) after the last keystroke before meaning results are added
        #[arg(long, default_value_t = 350)]
        pause_ms: u64,
    },
}

fn model_path(cli: &Cli) -> Result<PathBuf> {
    Ok(match &cli.model {
        Some(path) => path.clone(),
        None => model_spec(&cli.model_id)?.default_path(),
    })
}

fn open(cli: &Cli, folder: &Path) -> Result<Index> {
    Index::open(folder, cli.db.as_deref())
}

fn open_searcher(cli: &Cli, folder: &Path) -> Result<Searcher> {
    let idx = open(cli, folder)?;
    let empty: i64 = idx
        .conn
        .query_row("SELECT count(*) FROM files", [], |r| r.get(0))?;
    if empty == 0 {
        eprintln!(
            "note: index is empty; run `kbach-rs index {}` first",
            folder.display()
        );
    }
    Searcher::open_spec(
        idx,
        &model_path(cli)?,
        model_spec(&cli.model_id)?,
        !cli.without_filename,
    )
}

fn print_report(idx: &Index) -> Result<()> {
    println!(
        "folder : {}\nindex  : {}",
        idx.root.display(),
        idx.db_path.display()
    );
    let mut st = idx.conn.prepare(
        "SELECT f.path, f.kind, f.status, f.error, f.warnings,
                sum(p.ord > 0), sum(p.embed='done'), sum(p.embed='pending'), sum(p.embed='skip-numeric'), sum(p.embed='skip-short'), sum(p.embed='deferred')
         FROM files f LEFT JOIN passages p ON p.file_id=f.id GROUP BY f.id ORDER BY f.path",
    )?;
    let mut rows = st.query([])?;
    let (mut n, mut bad, mut tot) = (0, 0, [0i64; 6]);
    while let Some(r) = rows.next()? {
        let (path, kind, status, error, warnings): (
            String,
            String,
            String,
            Option<String>,
            String,
        ) = (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?);
        let c: Vec<i64> = (5..11)
            .map(|i| r.get::<_, Option<i64>>(i).unwrap_or(None).unwrap_or(0))
            .collect();
        for (t, v) in tot.iter_mut().zip(&c) {
            *t += v;
        }
        n += 1;
        let flag = match status.as_str() {
            "ok" => "ok",
            "no-text" => "NO-TEXT",
            "name-only" => "NAME",
            _ => "ERROR",
        };
        println!(
            "  [{flag:7}] {path}  ({kind}) passages={} vectors={} pending={} skip-numeric={} skip-short={} deferred={}",
            c[0], c[1], c[2], c[3], c[4], c[5]
        );
        for w in warnings.lines().filter(|w| !w.is_empty()) {
            println!("      warning: {w}");
        }
        if let Some(e) = error {
            if status == "error" {
                bad += 1;
            }
            println!(
                "      {}: {e}",
                if status == "error" { "error" } else { "note" }
            );
        }
    }
    println!(
        "files={n} errors={bad} passages={} vectors={} pending={} skipped(numeric)={} skipped(short)={} deferred={}",
        tot[0], tot[1], tot[2], tot[3], tot[4], tot[5]
    );
    if let Some(s) = idx.meta("skipped") {
        let m: std::collections::BTreeMap<String, usize> =
            serde_json::from_str(&s).unwrap_or_default();
        if !m.is_empty() {
            let total: usize = m.values().sum();
            let mut v: Vec<_> = m.into_iter().collect();
            v.sort_by(|a, b| b.1.cmp(&a.1));
            let list: Vec<String> = v
                .iter()
                .take(12)
                .map(|(e, c)| format!(".{e}={c}"))
                .collect();
            println!(
                "not indexed (unsupported type): {total} files: {}",
                list.join(" ")
            );
        }
    }
    Ok(())
}

fn print_hits(hits: &[kbach_core::search::Hit]) {
    if hits.is_empty() {
        println!("no results");
    }
    for (i, h) in hits.iter().enumerate() {
        let mut bits = vec![format!("[{}]", h.reason)];
        if let Some(z) = h.z {
            bits.push(format!("z={z:.2} cos={:.3}", h.cos.unwrap_or(0.0)));
        }
        if h.coverage > 0.0 {
            bits.push(format!("cov={:.2}", h.coverage));
        }
        if h.weak {
            bits.push("(weaker match)".into());
        }
        println!(
            "{}. {}  {}\n     <{}> {}",
            i + 1,
            h.path,
            bits.join(" "),
            h.loc,
            h.snippet
        );
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    model_spec(&cli.model_id)?;
    match &cli.cmd {
        Cmd::BenchNames => {
            let table = kbach_core::names::FilenameTable::new(
                (0..1_000_000).map(|i| format!("របាយការណ៍ sales invoice project {i}.xlsx")),
            );
            for query in ["invoice", "របាយការណ៍", "999999", "absent"] {
                let mut times = Vec::new();
                for _ in 0..12 {
                    let t = Instant::now();
                    let hits = std::hint::black_box(table.search(query));
                    times.push(t.elapsed().as_secs_f64() * 1000.0);
                    std::hint::black_box(hits);
                }
                times.sort_by(f64::total_cmp);
                println!(
                    "{query}: median {:.2} ms, max {:.2} ms",
                    times[6], times[11]
                );
            }
        }
        Cmd::IndexLocations { no_embed } => {
            let config = kbach_core::config::Config::load(&kbach_core::config::Config::path())?;
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::scope(|scope| -> Result<()> {
                scope.spawn(move || {
                    for event in rx {
                        eprintln!("{event:?}");
                    }
                });
                let mut emb = if *no_embed {
                    None
                } else {
                    Some(Embedder::load_spec(
                        &model_path(&cli)?,
                        config.force_cpu,
                        model_spec(&cli.model_id)?,
                        !cli.without_filename,
                    )?)
                };
                kbach_core::locations::index(
                    &config.locations,
                    emb.as_mut(),
                    &tx,
                    &std::sync::atomic::AtomicBool::new(false),
                )?;
                drop(tx);
                Ok(())
            })?;
        }
        Cmd::SearchLocations { query, args } => {
            let config = kbach_core::config::Config::load(&kbach_core::config::Config::path())?;
            println!(
                "{}",
                serde_json::to_string_pretty(&kbach_core::locations::search_with_cpu(
                    &config.locations,
                    &model_path(&cli)?,
                    query,
                    args.opts(),
                    config.force_cpu
                )?)?
            );
        }
        Cmd::Index {
            folder,
            no_embed,
            all_vectors,
        } => {
            let mut idx = open(&cli, folder)?;
            let st = idx.scan(|m| eprintln!("{m}"))?;
            println!(
                "scan   : new={} changed={} unchanged={} removed={} errors={} passages_added={} vectors_reused={} in {:.2}s",
                st.new, st.changed, st.unchanged, st.removed, st.errors, st.passages_added, st.vectors_reused, st.seconds
            );
            if !no_embed {
                let t0 = Instant::now();
                match Embedder::load_spec(
                    &model_path(&cli)?,
                    false,
                    model_spec(&cli.model_id)?,
                    !cli.without_filename,
                ) {
                    Ok(mut emb) => {
                        let load = t0.elapsed().as_secs_f64();
                        let es = idx.embed_pending(&mut emb, *all_vectors, |d, n| {
                            if d % 256 == 0 || d == n {
                                eprintln!("  embedded {d}/{n}");
                            }
                        })?;
                        println!(
                            "embed  : model load {load:.2}s; embedded now={} in {:.2}s ({:.1}/s); vectors total={} skipped numeric={} short={} deferred={}",
                            es.embedded_now,
                            es.seconds,
                            es.embedded_now as f64 / es.seconds.max(1e-9),
                            es.total_done,
                            es.skipped_numeric,
                            es.skipped_short,
                            es.deferred
                        );
                    }
                    Err(e) => println!("embed  : skipped: {e:#}"),
                }
            }
            print_report(&idx)?;
        }
        Cmd::Report { folder } => print_report(&open(&cli, folder)?)?,
        Cmd::Extract { folder } => {
            let mut idx = open(&cli, folder)?;
            idx.scan(|_| {})?;
            let mut st = idx.conn.prepare(
                "SELECT f.path, f.status, p.loc, p.embed, p.text FROM passages p JOIN files f ON f.id=p.file_id ORDER BY f.path, p.ord",
            )?;
            let mut rows = st.query([])?;
            let mut last = String::new();
            while let Some(r) = rows.next()? {
                let (path, status, loc, embed, text): (String, String, String, String, String) =
                    (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?);
                if path != last {
                    println!("=== {path} [{status}]");
                    last = path;
                }
                println!("  <{loc}> [{embed}] {}", text.replace('\n', " ⏎ "));
            }
        }
        Cmd::Search {
            folder,
            query,
            args,
            json,
        } => {
            let t0 = Instant::now();
            let mut s = open_searcher(&cli, folder)?;
            let (hits, tm) = s.search(query, args.opts())?;
            let wall = t0.elapsed().as_secs_f64() * 1e3;
            if *json {
                println!(
                    "{}",
                    serde_json::json!({"results": hits, "timing": tm, "open_ms": s.open_ms, "model_ms": s.model_ms, "wall_ms": wall})
                );
            } else {
                print_hits(&hits);
                println!(
                    "-- {} files, {} vectors | open {:.1} ms, model load {:.0} ms, query {:.1} ms (keyword {:.1}, embed {:.1}, meaning {:.1}) | wall {:.0} ms",
                    s.n_files(), s.n_vectors(), s.open_ms, s.model_ms, tm.total_ms, tm.lexical_ms, tm.embed_ms, tm.semantic_ms, wall
                );
            }
        }
        Cmd::Eval {
            folder,
            gate,
            verbose,
            queries,
        } => {
            let mut s = open_searcher(&cli, folder)?;
            eval::run(&mut s, queries.as_deref(), *gate, *verbose)?;
        }
        Cmd::EvalExtract { folder, queries } => {
            let mut idx = open(&cli, folder)?;
            idx.scan(|_| {})?;
            let ok = eval::extract_checks(&idx, queries.as_deref())?;
            std::process::exit(if ok { 0 } else { 1 });
        }
        Cmd::Serve {
            folder,
            args,
            preload,
        } => {
            let mut s = open_searcher(&cli, folder)?;
            if *preload {
                s.load_model()?;
            }
            let out = std::io::stdout();
            let mut out = out.lock();
            writeln!(
                out,
                "{}",
                serde_json::json!({"ready": true, "files": s.n_files(), "vectors": s.n_vectors(), "open_ms": s.open_ms, "model_ms": s.model_ms})
            )?;
            out.flush()?;
            for line in std::io::stdin().lock().lines() {
                let line = line?;
                if line.trim().is_empty() {
                    continue;
                }
                let reply = serve_one(&mut s, &line, *args);
                writeln!(out, "{reply}")?;
                out.flush()?;
            }
        }
        Cmd::Live {
            folder,
            args,
            pause_ms,
        } => {
            let s = open_searcher(&cli, folder)?;
            live::run(s, args.opts(), *pause_ms)?;
        }
    }
    Ok(())
}

/// One JSON-lines request: {"q": str, "meaning"?: bool, "top"?: n, "rank"?: "digup"|"rrf", "embed_ahead"?: bool}.
/// `embed_ahead` only computes and caches the query vector (sent while the user is still typing).
fn serve_one(s: &mut Searcher, line: &str, d: SearchArgs) -> serde_json::Value {
    let req: serde_json::Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => return serde_json::json!({"error": format!("bad request: {e}")}),
    };
    let q = req["q"].as_str().unwrap_or("").to_string();
    let t0 = Instant::now();
    if req["embed_ahead"].as_bool() == Some(true) {
        return match s.query_vec(&q) {
            Ok((_, cached)) => {
                serde_json::json!({"q": q, "embedded": true, "cached": cached, "ms": t0.elapsed().as_secs_f64() * 1e3})
            }
            Err(e) => serde_json::json!({"q": q, "error": format!("{e:#}")}),
        };
    }
    let mut o = d.opts();
    if let Some(m) = req["meaning"].as_bool() {
        o.meaning = m;
    }
    if let Some(t) = req["top"].as_u64() {
        o.top = t as usize;
    }
    if req["rank"].as_str() == Some("rrf") {
        o.rank = Rank::Rrf;
    }
    let model_before = s.model_ms;
    match s.search(&q, o) {
        Ok((hits, tm)) => serde_json::json!({
            "q": q, "meaning": o.meaning, "results": hits, "timing": tm,
            "model_load_ms": if s.model_ms != model_before { s.model_ms } else { 0.0 },
        }),
        Err(e) => serde_json::json!({"q": q, "error": format!("{e:#}")}),
    }
}
