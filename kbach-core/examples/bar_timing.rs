//! Times the docked bar's search: the full keyword search that discards content hits ("full")
//! against the file-name-only path ("names"), over the locations in the app's config. Opens the
//! indexes read-only. Usage: cargo run --release -p kbach-core --example bar_timing -- "Field BG" ...
use kbach_core::{
    config::Config,
    locations::LocationSearch,
    search::{Opts, Rank},
};
use std::{path::Path, time::Instant};

fn main() -> anyhow::Result<()> {
    let config = Config::load(&Config::path())?;
    let queries: Vec<String> = std::env::args().skip(1).collect();
    let queries = if queries.is_empty() {
        vec![
            "Field BG".into(),
            "Khmer New Year".into(),
            "water festival".into(),
        ]
    } else {
        queries
    };
    let opts = Opts {
        meaning: false,
        rank: Rank::Digup,
        top: 50,
        gate: 1.5,
    };
    for mode in ["full", "names"] {
        // A fresh searcher per mode: the first query pays for opening the indexes.
        let mut search = LocationSearch::new(Path::new("unused"));
        for query in &queries {
            let mut times = Vec::new();
            let mut rows = 0;
            for _ in 0..4 {
                let t = Instant::now();
                let hits = if mode == "full" {
                    let hits = search.search(&config.locations, false, query, opts, Err)?;
                    hits.into_iter().filter(|h| h.hit.rank().filename).count()
                } else {
                    search
                        .search_names(&config.locations, false, query, opts.top, Err)?
                        .len()
                };
                times.push(t.elapsed().as_secs_f64() * 1e3);
                rows = hits;
            }
            println!(
                "{mode:5} {query:16} name rows {rows:3}  first {:8.1} ms  warm {:?}",
                times[0],
                times[1..].iter().map(|t| t.round()).collect::<Vec<_>>()
            );
        }
    }
    Ok(())
}
