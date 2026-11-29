# kbach-search build brief

**Goal:** turn the `kbach-rs` MVP into **kbach-search**, a Windows launcher summoned by pressing Ctrl twice that searches whole drives or folders by filename, by text, and by meaning (Khmer and English), with meaning search on the GPU through DirectML and the CPU as fallback.

Fixed constraints: `GLOSSARY.md` (use its terms exactly), `docs/adr/0001-windows-launcher-in-process.md`, `docs/adr/0002-granite-r2-97m-onnx-replaces-gemma.md`, `docs/adr/0003-drive-scan-by-directory-walk.md`. Visual reference: `docs/plan/launcher-mockup.html`. Model research: `doc/research/granite-embedding-models.md`.

## Decisions (settled with the user, do not reopen)

1. Windows-only app, built on Linux with `cargo xwin build --release --target x86_64-pc-windows-msvc` (`cargo-xwin` and the msvc target are installed). The user tests the exe on a Windows machine. No CI.
2. Cargo workspace in `kbach-rs/`: `kbach-core` (library: extract, textnorm, index, search, embed, scan, config), `kbach-cli` (binary still named `kbach-rs`; eval, report, extract, index, search, live, serve), `kbach-search` (Slint app, `kbach-search.exe`). The app calls `kbach-core` in-process.
3. EmbeddingGemma 2 and the vendored llama.cpp (`vendor/`, `scripts/vendor-llama.sh`, `llama-cpp-*` deps) are deleted everywhere.
4. Meaning model: `ibm-granite/granite-embedding-97m-multilingual-r2`, IBM's own `onnx/model.onnx` (fp32) on both GPU and CPU, `tokenizer.json` via the `tokenizers` crate, CLS pooling, L2-normalised, 384-d, max 512 tokens. Check the model card / `config_sentence_transformers.json` for any query/passage prompts and use exactly what it says. Runtime: `ort` with the DirectML execution provider on Windows, CPU provider fallback; a config setting forces CPU; the app reports the device in use (adapter name or "CPU"). Linux CLI uses the CPU provider. Index fingerprint covers model file + pooling + max tokens, not the device. Default model dir: `%LOCALAPPDATA%\kbach-search\models\` (Linux: existing cache base); print the download commands if missing. Only if first-index CPU throughput is far below today's, add `onnx/model_quint8_avx2.onnx` for CPU and report numbers.
5. Passages keep the current ~1,800-char chunking; embed up to 512 tokens.
6. **Search locations** are whole drives (checkbox list of this PC's volumes with label and size, no network drives, removable allowed) or single folders ("Add a folder", Windows folder picker). First run: fixed drives pre-ticked, nothing starts until "Start indexing".
7. **Excluded folders** (editable): `C:\Windows`, `Program Files`, `Program Files (x86)`, `ProgramData`, `AppData`, `$Recycle.Bin`, `System Volume Information`, `node_modules`, `.git`, `target`, `__pycache__`, and anything with the hidden or system attribute.
8. Every file is indexed by filename. Only `.docx .xlsx .txt .md` and SpreadsheetML up to 20 MB get text and meaning vectors. PDFs are filename-only on Windows (Linux CLI keeps `pdftotext`).
9. Scan: parallel directory walk, no admin, no MFT/USN; skip directories whose mtime is unchanged since the last scan.
10. Order: filenames for all locations first, then text extraction, then meaning vectors in the background (most recently modified first, low thread priority). Footer shows stage and counts, e.g. "Meaning search ready for 1,240 of 3,900 documents".
11. Filename search: in-memory normalised names, parallel scan per keystroke, target < 50 ms at 1M files (prove with a synthetic benchmark). If missed, switch to a SQLite trigram index and report.
12. One index per volume keyed by volume serial number (folders: per folder path), under `%LOCALAPPDATA%\kbach-search\`. Disconnected volumes keep their index and are left out of results. Config: `%APPDATA%\kbach-search\config.toml`.
13. Live search: keyword results on each keystroke; meaning results merged after a 350 ms pause; the selected row stays on the same file when meaning results arrive. Targets: keyword < 50 ms, meaning < 100 ms after the pause (warm), unchanged re-check < 0.5 s.
14. Launcher: one frameless ~640 px window, centred, Esc or focus loss hides it, tray icon (Open, Settings, Reindex, Quit), "Start with Windows" setting off by default. Summon: Ctrl released then Ctrl pressed again within 350 ms with no other key between, either Ctrl, via a `WH_KEYBOARD_LL` hook; summon toggles the launcher.
15. Slint with the winit backend and femtovg renderer, software renderer fallback.
16. Result row (see mockup): file-type tile (generic glyph, no Office logos), filename with matched text in the accent colour, grey path, `Ctrl+N` on the right; a third line only for content or meaning hits: match source label ("Text" or "Meaning"), location and snippet. Text matches in accent blue, meaning passages with a teal label and dotted teal underline. Keys: Enter or Ctrl+1…5 open the file (Windows shell), Ctrl+Enter opens the containing folder, Ctrl+C copies the path, Up/Down move. First run empty state: "No folders to search yet" + "Add a folder" (Ctrl+O). Footer: indexing stage left, meaning device right.
17. Fonts: MiSans Khmer / MiSans Latin when installed on the PC; otherwise bundled Noto Sans Khmer and Inter (both OFL, ship their licence files). Light/dark follows Windows. Palette tokens are in the mockup CSS (`.l` light, `.d` dark).
18. Ship a portable zip in `dist/`: `kbach-search.exe`, `onnxruntime.dll`, `DirectML.dll`, the model + tokenizer, fonts, licences.

Out of scope: MFT/USN, PDF text on Windows, OCR, file watcher, installer, auto-update, network drives, CI, non-Windows app builds, Granite R1 107m comparison.

## Data shapes to build around (model the domain; no parallel booleans)

- `SearchLocation { id: LocationId, root: Root, excluded: Vec<PathBuf> }` with `enum Root { Volume { serial: u32, label: String, mount: Option<PathBuf> }, Folder(PathBuf) }`. `mount: None` = disconnected.
- `enum MatchSource { Filename { spans }, Text { location, snippet, spans }, Meaning { location, passage, score } }` on each result.
- `enum IndexStage { Idle, Scanning { files_seen }, Extracting { done, total }, Embedding { done, total }, Ready }` per location, folded into one footer status.
- `enum Device { DirectMl { adapter: String }, Cpu }`.
- `SummonDetector`: pure state machine `fn on_key(&mut self, ev: KeyEvent, t: Instant) -> bool` (true = summon). States: Idle → FirstDown → FirstUp(t) → fire on second Ctrl down within 350 ms; any other key or a held Ctrl resets. The Win32 hook only feeds it.
- `LauncherModel`: pure view model (query, rows, selected file id, stage, device) updated by `KeywordResults` and `MeaningResults` messages; selection keyed by file id, not row index. Slint only renders it.

## Phases (each ends green before the next; commit each)

**A. Core swap (Linux-verifiable).** Workspace split; delete Gemma/llama.cpp; Granite R2 ONNX embedder; regenerate `tests/data/ref_vectors.json` with sentence-transformers in `../.venv` (install what it needs; `scripts/make_ref_vectors.py`); vector test cosine > 0.99. Run `kbach-rs eval ../demo/corpus` and the 8 re-test queries from `kbach-rs/README.md` on `../testing-document`. **Bar: ≥ 19/25 on the demo eval, keyword-only 14/25 unchanged.** If R2 lands below 19, stop and report; do not tune the threshold to the eval set beyond re-checking the default gate.
**B. Drive-scale core.** Search locations, excluded folders, per-volume index, parallel scan with mtime skip, staged indexing with progress events, multi-location merged search, config load/save, in-memory filename search + synthetic 1M benchmark. Tests at these seams (behaviour, not internals): scanner skips excluded/hidden and unchanged dirs; index follows a re-lettered volume; merged ranking across two locations; config round trip; benchmark reported.
**C. Windows app.** `kbach-search` crate: Slint UI per mockup, `LauncherModel` + `SummonDetector` with unit tests, Win32 hook, tray, autostart setting, drive picker, folder picker, open/reveal/copy, DirectML device selection and label, font fallback. Builds with `cargo xwin`; package the zip; write `docs/windows-run-checklist.md` for the user (summon, GPU label, Khmer rendering, open file/folder, add drive/folder, reindex, CPU-forced mode).

## Done when

`cargo test --release` passes on Linux; demo eval ≥ 19/25 with the 8 queries reported; 1M filename benchmark reported; `cargo xwin build --release` produces `dist/kbach-search-windows-x64.zip`; checklist written. Update `kbach-rs/README.md` to the new reality (keep it short).
