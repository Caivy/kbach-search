//! Labeled retrieval eval over the demo corpus, reusing the Python MVP's queries and extraction checks
//! (exported to eval/demo_eval.json by scripts/export_demo_eval.py). Top-1 correct; absent = empty result.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::index::Index;
use crate::search::{Opts, Rank, Searcher};
use crate::textnorm::norm;

#[derive(Deserialize)]
struct Query {
    category: String,
    query: String,
    want: Vec<String>,
}

#[derive(Deserialize)]
struct Check {
    file: String,
    needle: String,
    loc: String,
}

#[derive(Deserialize)]
struct EvalFile {
    queries: Vec<Query>,
    extract_checks: Vec<Check>,
    python_hybrid: BTreeMap<String, BTreeMap<String, u32>>,
}

const BUILTIN: &str = include_str!("../eval/demo_eval.json");

fn load(path: Option<&Path>) -> Result<EvalFile> {
    let s = match path {
        Some(p) => {
            std::fs::read_to_string(p).with_context(|| format!("reading {}", p.display()))?
        }
        None => BUILTIN.to_string(),
    };
    Ok(serde_json::from_str(&s)?)
}

pub fn run(s: &mut Searcher, path: Option<&Path>, gate: f32, verbose: bool) -> Result<()> {
    let ev = load(path)?;
    let modes: Vec<(&str, Opts)> = vec![
        (
            "keyword",
            Opts {
                meaning: false,
                rank: Rank::Digup,
                top: 10,
                gate,
            },
        ),
        (
            "digup",
            Opts {
                meaning: true,
                rank: Rank::Digup,
                top: 10,
                gate,
            },
        ),
        (
            "rrf",
            Opts {
                meaning: true,
                rank: Rank::Rrf,
                top: 10,
                gate,
            },
        ),
    ];
    let mut cats: Vec<String> = Vec::new();
    // (category, mode) -> (top1 count, n, reciprocal-rank sum)
    let mut res: BTreeMap<(String, &str), (u32, u32, f64)> = BTreeMap::new();
    let mut fails = Vec::new();
    let mut lat: Vec<f64> = Vec::new();
    for q in &ev.queries {
        if !cats.contains(&q.category) {
            cats.push(q.category.clone());
        }
        for (name, o) in &modes {
            let (hits, tm) = s.search(&q.query, *o)?;
            if o.meaning && !tm.embed_cached {
                lat.push(tm.total_ms);
            }
            let files: Vec<&str> = hits.iter().map(|h| h.path.as_str()).collect();
            let (ok, rr) = if q.want.is_empty() {
                (files.is_empty(), 0.0)
            } else {
                let rr = files
                    .iter()
                    .position(|f| q.want.iter().any(|w| w == f))
                    .map(|i| 1.0 / (i as f64 + 1.0))
                    .unwrap_or(0.0);
                (
                    files.first().is_some_and(|f| q.want.iter().any(|w| w == f)),
                    rr,
                )
            };
            let e = res.entry((q.category.clone(), name)).or_default();
            e.0 += ok as u32;
            e.1 += 1;
            e.2 += rr;
            if !ok {
                let top: Vec<String> = hits
                    .iter()
                    .take(2)
                    .map(|h| {
                        format!(
                            "{} [{}{}]",
                            h.path,
                            h.reason,
                            h.z.map(|z| format!(" z={z:.2}")).unwrap_or_default()
                        )
                    })
                    .collect();
                fails.push(format!(
                    "FAIL {name:8} {:10} \"{}\" -> [{}]",
                    q.category,
                    q.query,
                    top.join(", ")
                ));
            }
        }
    }
    println!("gate z >= {gate}; top-1 correct / n (absent: correct = empty result). Python columns: README hybrid numbers.");
    let py = ["lexical", "gemma", "dual"];
    print!("{:12}{:>3}", "category", "n");
    for (m, _) in &modes {
        print!("{:>9}", m);
    }
    for p in py {
        print!("{:>10}", format!("py:{p}"));
    }
    println!();
    let mut totals = vec![0u32; modes.len()];
    let mut pytot = [0u32; 3];
    let mut n_all = 0;
    for c in &cats {
        let n = res[&(c.clone(), modes[0].0)].1;
        n_all += n;
        print!("{c:12}{n:>3}");
        for (i, (m, _)) in modes.iter().enumerate() {
            let v = res[&(c.clone(), *m)].0;
            totals[i] += v;
            print!("{:>9}", format!("{v}/{n}"));
        }
        for (i, p) in py.iter().enumerate() {
            let v = ev
                .python_hybrid
                .get(*p)
                .and_then(|m| m.get(c))
                .copied()
                .unwrap_or(0);
            pytot[i] += v;
            print!("{:>10}", format!("{v}/{n}"));
        }
        println!();
    }
    print!("{:12}{n_all:>3}", "TOTAL");
    for t in &totals {
        print!("{:>9}", format!("{t}/{n_all}"));
    }
    for t in &pytot {
        print!("{:>10}", format!("{t}/{n_all}"));
    }
    println!();
    let mrr: Vec<String> = modes
        .iter()
        .map(|(m, _)| {
            let (sum, n) = cats
                .iter()
                .filter(|c| *c != "absent")
                .map(|c| res[&(c.clone(), *m)])
                .fold((0.0, 0u32), |a, b| (a.0 + b.2, a.1 + b.1));
            format!("{m}={:.3}", sum / n as f64)
        })
        .collect();
    println!("MRR (non-absent): {}", mrr.join(", "));
    if !lat.is_empty() {
        lat.sort_by(f64::total_cmp);
        println!(
            "meaning query latency (uncached embed, in-process): median {:.1} ms, max {:.1} ms over {} queries",
            lat[lat.len() / 2],
            lat[lat.len() - 1],
            lat.len()
        );
    }
    if verbose {
        for f in &fails {
            println!("{f}");
        }
    }
    Ok(())
}

/// A check passes when one extracted unit (row / page / line) at a location starting with `loc`
/// contains the needle (after normalisation).
pub fn extract_checks(idx: &Index, path: Option<&Path>) -> Result<bool> {
    let ev = load(path)?;
    let (mut ok, mut tot) = (0, 0);
    for c in &ev.extract_checks {
        tot += 1;
        let mut st = idx.conn.prepare(
            "SELECT p.text, p.unit_locs FROM passages p JOIN files f ON f.id=p.file_id WHERE f.path=?1 AND p.ord>0",
        )?;
        let rows: Vec<(String, String)> = st
            .query_map([&c.file], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let needle = norm(&c.needle);
        let hit = rows.iter().any(|(text, locs)| {
            text.split('\n')
                .zip(locs.split('\n'))
                .any(|(line, loc)| loc.starts_with(&c.loc) && norm(line).contains(&needle))
        });
        ok += hit as u32;
        println!(
            "{}  {}: \"{}\" @ {}",
            if hit { "PASS" } else { "FAIL" },
            c.file,
            c.needle,
            c.loc
        );
        if !hit {
            for (text, locs) in rows.iter().take(3) {
                println!(
                    "      extracted: {:?} | {:?}",
                    locs.split('\n').take(3).collect::<Vec<_>>(),
                    text.chars().take(120).collect::<String>()
                );
            }
        }
    }
    println!("extraction checks: {ok}/{tot}");
    Ok(ok == tot)
}
