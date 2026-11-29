# Phase B: drive-scale core

Linux development machine, 16 logical CPU threads, release profile, Granite R1
107m fp32. Phase C has not started. Evidence: [benchmark](phase-b/bench-names.txt),
[demo eval](phase-b/eval.txt), [scan summary](phase-b/scan.txt),
[release tests](phase-b/tests.txt), [Windows cross-check](phase-b/windows-check.txt).

## Measurements

- Demo: fresh SQLite database, scan + extract + embed, then the unchanged 25-query
  eval (also rerun against a fresh config-driven staged index): **22/25 meaning, 14/25 keyword-only**. No gate changes (1.5).
- `index ../testing-document --no-embed`: fresh scan/extraction **11.22 s**;
  unchanged second scan **0.23 s**. Both scan timers exclude the CLI's verbose
  report printing. **8,838 files**, **12,672 content passages**, zero errors.
  Unsupported files now receive filename passages; they were previously skipped.
- `bench-names`: one million normalized bilingual filenames of the form
  `របាយការណ៍ sales invoice project N.xlsx`, 12 queries per query string, 16 Rayon
  threads. Construction/normalization excluded; query normalization, parallel
  scan and complete hit-vector allocation included. Median / maximum:

  | Query | Median ms | Maximum ms |
  | --- | ---: | ---: |
  | invoice | 8.95 | 11.09 |
  | របាយការណ៍ | 9.05 | 9.99 |
  | 999999 | 4.87 | 6.36 |
  | absent | 4.54 | 4.94 |

  The first two queries each return all one million names. The 50 ms target
  passes, so no SQLite trigram fallback was needed for filename lookup.

## Verified behavior

`cargo test --release` covers the existing text normalization, chunking,
extraction/search and reference-vector checks, plus four new integration tests:

- Excluded folders and hidden folders are skipped. A second scan reads zero
  directory listings; editing a file inside an unchanged directory is still detected.
- A volume's index path and indexed files survive changing its mount path.
  Disconnecting it returns no results while its SQLite file remains.
- Config round-trip retains locations and launcher flags; two search locations
  merge into a ranked list with an exact filename ahead of a prefix match.
  Both filename stages precede either extraction stage.
- Cancelling a scan retains previously indexed files.

`cargo xwin check -p kbach-core --target x86_64-pc-windows-msvc` passes.
Windows APIs compile; physical drive enumeration, hidden/system attributes and
thread priority still require execution on Windows.

## Implementation notes and deviations

- Linux volume enumeration deliberately exposes only `/` with a derived serial;
  arbitrary folders remain usable as search locations. Windows uses logical-drive
  enumeration, excludes network drives, and resolves mounts by serial on open.
- Cached directory listings avoid `read_dir` when mtime is unchanged. File metadata
  is still checked: directory mtimes do not change when existing file contents do.
  Symlinks are not followed. Every file is filename-searchable; supported content
  is capped at 20 MiB. `.xls`/`.xml` content requires a SpreadsheetML signature;
  binary `.xls` and `.xlsm` remain filename-only. Linux retains PDF text extraction.
- The staged API uses one worker thread, channel events per search location and
  cancellation between files or 64-passage embedding batches.
  A fresh CLI staged run emitted filenames → extraction → 12/12 embeddings →
  Ready; see [the stage log](phase-b/stages.txt). Embedding priority
  is lowered on that worker and passages are globally ordered by file mtime.
- The merged convenience search API opens each connected index on each call.
  The app can retain individual `Searcher` instances for resident live search;
  the existing single-folder live/serve commands retain their resident behavior.
- A full disk interrupted one release-link run. Obsolete generated llama build
  artifacts and debug build cache were removed, then verification reran.
- ONNX Runtime's cross-build DLL-copy step needed generated `debug/build/examples`
  and `debug/build/deps` directories created before the cross-check succeeded.

## Commits

- `beedebb`: search locations, parallel scan, staged indexing, merged search, config,
  benchmark command and seam tests.
- This report, evidence and CLI documentation are committed separately.
