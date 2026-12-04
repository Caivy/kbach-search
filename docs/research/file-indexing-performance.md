# File indexing performance in Anything, goz, and Kbach

On DESKTOP-V18HNRG, the startup changes reduced the fresh-index median for the first correct filename from 4.96 s to 0.65 s. Discovery now starts before model initialization, filename batches appear as they commit, vector reads are deferred on the keyword path, and only the first page is sorted. SQLite and the unprivileged directory walk support the same search locations. Setup now absorbs Defender's first-run scan of the executable. On the first launch after install, whole C: and D: drive searches showed the first correct filename at a 0.68–0.70 s median, down from 2.04–2.18 s.

Research date 2026-12-01. Inspected Anything at `90c4d8a`, goz v0.7.2 at `470cada`, DigUp at `dc2651a`, and Kbach at `840ac75`.

## How the indexers work

| Project | Initial build and updates | Search path |
| --- | --- | --- |
| Anything | Walks directories with a bounded work queue on Windows, Linux, and macOS. On NTFS it can read the master file table (MFT) through an elevated helper. It publishes a cached per-volume snapshot before rebuilding when needed. | Stores names and lowercase names in contiguous buffers. Stores parent IDs and reconstructs paths on demand. Precomputes sort orders. Cancels stale keystroke queries cooperatively. [Architecture](https://github.com/PierrunoYT/Anything/blob/90c4d8a8029826ae1ad239d5fa26c0dfb43455ff/docs/architecture.md), [indexer](https://github.com/PierrunoYT/Anything/blob/90c4d8a8029826ae1ad239d5fa26c0dfb43455ff/src/indexer.rs#L201-L282) |
| goz | Bootstraps fixed NTFS volumes with `FSCTL_QUERY_FILE_LAYOUT` and falls back to `FSCTL_ENUM_USN_DATA`. Tails the USN change journal and rebuilds when continuity is lost. Keeps its index in memory and rereads the file tables at daemon startup. | Interns names and scans a contiguous buffer of distinct folded names with `memmem`. Entry references support pagination, and child links limit a folder-scoped query to its subtree. `content:` reads candidate files at query time. [Bootstrap](https://github.com/mustafaahci/goz/blob/470cada9317a205330b50e62bbde8faace94312c/crates/goz-daemon/src/bootstrap.rs#L182-L280), [design](https://github.com/mustafaahci/goz/blob/470cada9317a205330b50e62bbde8faace94312c/docs/DESIGN.md#L12-L50), [content queries](https://github.com/mustafaahci/goz/blob/470cada9317a205330b50e62bbde8faace94312c/docs/USAGE.md#L135-L158) |
| DigUp | Prioritizes recent files and overlaps extraction and inference by preparing a batch ahead. Defers later passages and checks whether text is suitable for embeddings. | Keeps a resident helper and opens the searcher with vector loading deferred. [Indexer](https://github.com/ARahim3/DigUp/blob/dc2651ad8299160bbe91e972f857e1a1599a8419/Sources/DigUpKit/Indexer.swift#L137-L240), [search service](https://github.com/ARahim3/DigUp/blob/dc2651ad8299160bbe91e972f857e1a1599a8419/Sources/digup/SearchService.swift#L48-L85), [earlier Kbach research](digup-speed-and-khmer-retrieval-papers.md) |
| Kbach | Walks breadth-first with Rayon, filters for supported extensions, and reuses directory listings by modification time. Commits names each level, then rechecks file metadata for edits, extracts changed files, and writes passages and vectors. Extraction and embedding already overlap. | Keeps read-only SQLite searchers resident. Scans normalized filename and stem strings for filename tiers, queries FTS5 for content, and scores vectors for meaning. [Directory walk](../../kbach-core/src/scan.rs#L68-L186), [index writes](../../kbach-core/src/index.rs#L475-L537), [staged worker](../../kbach-core/src/locations.rs#L233-L343), [search](../../kbach-core/src/search.rs#L428-L505) |

## What the performance figures measure

- **Anything, project-reported.** Its unaided folder walk took **18.7 s** for 4.2 million SSD entries. Reloading that volume took **0.35 s**. The README gives **7–90 ms** for typical search, **35 ms** for an unfiltered search over 13 million entries, and about **1.6 GB** of memory. It omits the CPU and repeat statistics. The provided test measures a single search per query after a cache save and reload, and excludes startup and rendering from its query timer. The walk number is the portable fallback, with no quantitative MFT result in the README. [Performance](https://github.com/PierrunoYT/Anything/blob/90c4d8a8029826ae1ad239d5fa26c0dfb43455ff/README.md#L64-L74), [test](https://github.com/PierrunoYT/Anything/blob/90c4d8a8029826ae1ad239d5fa26c0dfb43455ff/src/walk.rs#L500-L541)
- **goz v0.7.2, project-reported.** On four NTFS volumes with about 4.85 million entries, gozd took **30–32 s** until results were complete. It can answer earlier with an incomplete flag. Everything 1.5 took **3 s** to reopen its cache or **12 s** to build after goz had warmed the filesystem cache. goz used **494 MB** of committed memory after indexing. Client queries took **24 ms** for `kernel32`, **56 ms** for `*.dll`, and **1,520 ms** to return roughly 3 million name-sorted matches for `e`. The query timers include process launch and output to `NUL`. The Everything 1.5 table uses three runs for Everything and twelve for goz. The separate Everything 1.4 comparison uses a warm index, two warmups, and six interleaved runs per client. Treat them as separate experiments. [Benchmark](https://github.com/mustafaahci/goz/blob/470cada9317a205330b50e62bbde8faace94312c/docs/BENCHMARKS.md#L1-L70)
- **goz first-page experiment, project-reported.** An earlier v0.4.0 run returned the first 100 name-sorted rows for a 3.05 million-match query in **51 ms** including process launch, best of five. goz could walk matching names in order and expand references only to fill the page. Kbach would need to preserve its exact, prefix, substring, and recency ordering when testing a similar optimization. [First-page benchmark](https://github.com/mustafaahci/goz/blob/470cada9317a205330b50e62bbde8faace94312c/docs/BENCHMARKS.md#L72-L82)
- **Kbach Phase B, historical.** The old run recorded **11.22 s** for 8,838 files with extraction and no embeddings, and **0.23 s** for the unchanged extraction pass. `ScanStats.seconds` starts in `scan_report`, after `scan_names`. The separate **4.54–9.05 ms** median range came from `bench-names`, which scans a synthetic array of one million pre-normalized names. It bypasses the production searcher's SQLite refresh, content queries, and combined ranking. The Phase B corpus also predates the current document extension filter. [Phase B report](../verification/phase-b.md), [scan timer](../../kbach-core/src/index.rs#L531-L550), [name benchmark](../../kbach-cli/src/main.rs#L263-L284), [current file policy](../adr/0007-every-file-is-findable-by-name.md)

These timings cover different hardware, output sizes, and phases. They give no estimate of the speedup Kbach would get by replacing its indexer.

### Current Kbach core probe

Built the checked-in release `startup_probe` on Linux 7.2.15, ext4 on NVMe, Intel i5-12500H with 16 logical CPUs. Ran five alternating fresh-database and reused-database trials on one generated tree. The tree contained 10,000 generated entries plus a known test image. The final SQLite database contained 3,335 indexed files and 6,669 passages, with zero vectors or recorded extraction errors. Both expected query results appeared in each trial. The filesystem cache was left under normal OS control. [Probe source](../../kbach-core/examples/startup_probe.rs)

| Observation | Fresh database | Reused database |
| --- | ---: | ---: |
| Indexing completion, median and range | 0.44 s (0.43–0.45 s) | 0.05 s (0.05–0.05 s at printed precision) |
| First observed matching result, median and range | 107 ms (106–110 ms) | 115 ms (114–120 ms) |

The first query starts after a 100 ms sleep in both cases and can include opening the searcher. The polling interval limits the first-result measurement. Interpret completion as an observation on this corpus. The run combines CPU, I/O, and SQLite costs. It runs the core without the launcher, model initialization, or vector data. Reproduce with `cargo run --offline --locked --release -p kbach-core --example startup_probe -- <scratch-dir> 10000`. Pass `--fresh` on alternating runs to remove the probe's database under that scratch directory.

### Windows launcher baseline

Tested the installed Windows x64 launcher 0.1.0 on DESKTOP-V18HNRG (Windows build 26100, Intel Core i5-10400F, 12 logical CPUs, 7.8 GiB RAM). The installed executable had SHA-256 `5589d65703a79c4f1f6d472c6aa3c8e48f301675f4247053eff16f269d1061c3`. The package did not identify its source commit. The launcher used its default femtovg renderer and bundled Granite R1 107M model, with inference forced to CPU.

A synthetic folder on the D: NTFS HDD contained 100 text files, one target PNG, and 9,900 unsupported files. Five alternating pairs ran with an empty index directory followed by a reopen of that same completed index. Each launch used an already configured folder and isolated settings and SQLite storage. The filesystem cache was left under normal OS control. Once the search field was visible, automation clicked it and typed `zephyr`. Screen captures and Windows OCR verified `zephyr audit marker.png` in the first result. Each trial ended with 101 files, 201 passages, and 100 vectors in SQLite.

| Observation, median (range) | Fresh index | Reused index |
| --- | ---: | ---: |
| Launch to first observed correct filename | 4.96 s (4.17–5.31 s) | 0.62 s (0.61–0.71 s) |
| Query input to first observed correct filename | 4.50 s (3.78–4.83 s) | 0.23 s (0.20–0.26 s) |
| Launch to observed `Ready` footer | 5.10 s (4.74–5.44 s) | 4.16 s (3.99–4.72 s) |

| Pair | Fresh filename (ms) | Reused filename (ms) | Fresh ready (ms) | Reused ready (ms) |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 5,309 | 622 | 5,443 | 4,719 |
| 2 | 5,172 | 671 | 5,290 | 4,156 |
| 3 | 4,174 | 609 | 4,736 | 3,993 |
| 4 | 4,964 | 623 | 5,102 | 4,292 |
| 5 | 4,214 | 707 | 4,842 | 4,014 |

The interval from the last screen capture without the expected row to the first capture with it was 76–707 ms for fresh runs and 49–64 ms for reused runs. The `Ready` footer was sampled after the first match, so its timestamps also represent observations. These runs cover one selective English query and a synthetic corpus with CPU inference. They do not measure DirectML latency, first meaning result latency, or the portion of startup spent initializing the model. A reused index consistently served the filename several seconds before the indexing worker showed `Ready`.

### Windows launcher after the startup changes

Repeated the five paired runs using a Windows MSVC release build from the working tree and the same corpus, model, settings, and screen capture harness. The optimized executable had SHA-256 `390a2b02d3a685e7b8535b60cd461efec579f8bb8c0d03175e03508dc75be2f0`. All ten trials returned the expected filename and ended with 101 files, 201 passages, and 100 vectors in SQLite.

| Observation, median (range) | Fresh index | Reused index |
| --- | ---: | ---: |
| Launch to first observed correct filename | 0.65 s (0.60–2.02 s) | 0.62 s (0.55–0.63 s) |
| Query input to first observed correct filename | 0.23 s (0.15–0.27 s) | 0.21 s (0.16–0.23 s) |
| Launch to observed `Ready` footer | 4.80 s (4.69–7.55 s) | 4.17 s (4.09–4.62 s) |

| Pair | Fresh filename (ms) | Reused filename (ms) | Fresh ready (ms) | Reused ready (ms) |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 2,021 | 618 | 7,550 | 4,617 |
| 2 | 649 | 554 | 4,791 | 4,175 |
| 3 | 599 | 629 | 4,691 | 4,093 |
| 4 | 667 | 556 | 4,880 | 4,149 |
| 5 | 603 | 619 | 4,799 | 4,299 |

The first launch of the new executable took 1.87 s before the harness could enter the query, and the first matching frame was observed 147 ms later. The preceding frame was captured 80 ms earlier, so the measurement straddles the 2 s target. The other four fresh runs came in under 0.67 s. This benchmark times an already selected folder with a fresh index. Drive-wide scans and the time spent choosing search locations are outside the measurement.

### First launch after install

The 2.02 s outlier came from Windows Defender scanning the new executable before `main` ran. Setup now runs `kbach-search.exe --version` once after it copies files, so the scan happens during setup.

Each trial wrote the executable to a new folder with 16 random bytes appended, so Windows had never run that file before. The baseline launched the build above directly, as the finish page's Launch button does. The candidate ran `--version` first, as setup now does, and then launched. A stage harness recorded the time from spawn to `main` from the launcher log, to the window becoming visible, to query input, to the marker row committing in SQLite, and to the first screen capture where Windows OCR read the expected filename. Five alternating pairs ran per workload. The isolated index and logs lived on C: (NVMe), as the installed app's do. The whole-drive workload used the installed app's C: and D: volume locations and default exclusions in a separate profile, with about 31,700 documents on C: and 30,200 on D:. Its markers were `C:\Users\Admin\Downloads\quokka ledger marker.png` and the D: corpus marker. Directory metadata was warm from earlier runs. All 30 trials returned the expected filename.

| Launch to first observed correct filename, median (range) | Never-run executable | After setup's `--version` run |
| --- | ---: | ---: |
| C: and D: volumes, C: marker | 2.18 s (2.04–2.25 s) | 0.68 s (0.60–0.83 s) |
| C: and D: volumes, D: marker | 2.04 s (2.00–2.07 s) | 0.70 s (0.60–0.73 s) |
| Synthetic folder from the earlier runs | 2.00 s (1.96–2.03 s) | 0.56 s (0.56–0.58 s) |
| Spawn to `main`, all workloads | 1.48 s (1.34–1.51 s) | 17 ms (16–19 ms) |

The gain matches the time before `main`. A separate test timed spawn to exit for never-run copies of a 96 KB program that returns immediately. It took 59 ms bare, 944 ms with 29.5 MB of random bytes appended, and 1,377 ms with the 29.5 MB Kbach executable appended. Second runs took 7 ms. Waiting 3 s or 15 s between writing and running did not remove the cost, so Defender scans at first execution, about 46 ms per MB of this executable. The `--version` run took 1.40–1.64 s during setup.

With the scan moved, the remaining time splits into about 0.40–0.47 s until the window is visible, about 45 ms for the harness to focus it, and 0.11–0.31 s from input to the observed row, including a 54–108 ms gap between the last miss and the first hit. Filename discovery finished before input in every candidate trial. Two candidate runs on the synthetic folder waited for `Ready` at 4.98 s and 4.90 s and ended with 101 files, 201 passages, and 100 vectors.

A portable copy run without setup, or a build launched straight from the build folder, still pays the scan on its first launch. A smaller executable would shorten that scan. A relaunch within about 2 s of the previous instance ending spent 0.33–0.40 s before `main` even when the file had already been scanned. These runs did not explain that. An earlier test that put the isolated index on the D: HDD saw keyword searches stall 0.85–1.2 s during index commits. The installed app keeps its index on C:, so that layout is not representative.

## What to test in Kbach

1. **Measure first-run startup and meaning readiness on representative drives.** The launcher now publishes committed filename batches before loading the model. Keyword queries read filename and text data, and meaning queries load vectors when needed. Compare the first filename and first meaning results across CPU and DirectML and record peak memory. Measure a cold boot, where directory metadata is not cached, and the 0.40–0.47 s between spawn and the visible window. Check whether `onnxruntime.dll`, `DirectML.dll`, and `pdfium.dll` add first-load scans that delay meaning readiness after a fresh install. [Launcher startup](../../kbach-search/src/main.rs), [searcher open](../../kbach-core/src/search.rs), [location events](../../kbach-core/src/locations.rs)
2. **Measure discovery and unchanged rescans separately.** Time directory listing, filename upserts, cache serialization, per-file metadata checks, hashing, parsing, SQLite writes, and inference. Today the unchanged path still stats files, and `scan_names` still attempts an insert for each cached filename. If metadata dominates steady-state rescans, try a watcher that queues changed paths and falls back to reconciliation after overflow or disconnect. Keep an in-place edit inside an unchanged folder in the correctness corpus. If cold directory listing dominates, try bounded directory batches in the existing walk while keeping shallow results early. [Current cache and filename writes](../../kbach-core/src/index.rs#L475-L519), [file metadata check](../../kbach-core/src/index.rs#L580-L618), [Windows change notifications](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-readdirectorychangesw#remarks)
3. **Optimize the resident query only where a profile shows time spent.** Start with stale queries blocking newer ones and `refresh` issuing a count query for every search. Test latest-query coalescing and cooperative cancellation. Evaluate SQLite's connection-local `PRAGMA data_version` as a fast check for periods with no commits, with a correct invalidation path for edits, deletes, and same-count replacements. If broad match allocation or sorting dominates, try bounded top-k at the final ranking stage and compare exact top-50 results. If filename matching itself dominates, compare a contiguous normalized-name table against the current hash-map scan. Keep Kbach's Khmer normalization and verify Khmer substring, filename word coverage, and mixed-language queries. [Launcher queue](../../kbach-search/src/main.rs#L575-L634), [refresh and ranking](../../kbach-core/src/search.rs#L212-L251), [sort and limit](../../kbach-core/src/search.rs#L645-L659), [SQLite data version](https://www.sqlite.org/pragma.html#pragma_data_version)
4. **Defer an NTFS backend.** Revisit a metadata-only accelerator if Windows measurements show that cold discovery dominates the wait on representative NTFS drives. The directory walker covers unprivileged use and removable media. Any optional accelerator would need to match that walk's scope, exclusions, and visibility rules. It would leave downstream content extraction and embedding costs in place. [Kbach drive scanning decision](../adr/0003-drive-scan-by-directory-walk.md), [Anything fallback](https://github.com/PierrunoYT/Anything/blob/90c4d8a8029826ae1ad239d5fa26c0dfb43455ff/src/indexer.rs#L225-L263), [goz volume scope](https://github.com/mustafaahci/goz/blob/470cada9317a205330b50e62bbde8faace94312c/docs/DESIGN.md#L12-L24)

Use a fixed Windows folder tree and a real mixed-document corpus. Include fresh setup, cached reopen, an unchanged rescan, and an edit or rename. Record result counts and expected results, peak memory, time to first keyword and meaning results, and time until each stage is complete. For query latency, include selective and broad Khmer and English queries. Measure the top 50 through the resident launcher path. Compare release builds in interleaved runs and profile separately when a phase dominates.
