# Kbach Search

Kbach Search is a Windows desktop launcher for finding local Khmer and English documents by filename, exact identifier, text, or meaning. Choose drives or folders to index, then double-tap Ctrl to search from anywhere. Results can open the document or reveal it in Explorer. Indexing and search run locally.

Kbach Search finds any file by its name, and searches the text of TXT, Markdown, DOCX, XLSX, PPTX, and PDF files. Scanned PDFs require a text layer for content search.

## Run on Windows

Run `kbach-search-windows-x64-setup.exe` for a per-user install (administrator rights only if the Visual C++ runtime is missing; see [Windows installer](docs/windows-installer.md)), or extract the full portable ZIP and run `kbach-search.exe`, then choose your search locations in Settings and select **Start indexing**. Keep the runtime files beside the executable in the extracted folder.

Filename and text search work out of the box. Meaning search (topic and English↔Khmer matches) is optional: switch on **Options › General › Find documents by meaning** to download its 424 MB model once into `%LOCALAPPDATA%\kbach-search\models\granite-r1-107m\`; switching it off stops it, and **Remove model** frees the space. See [ADR 0006](docs/adr/0006-meaning-search-is-an-optional-download.md).

The app checks GitHub Releases when it starts. **Options › About** updates an installed copy after the download's checksum matches, then restarts the app. A portable copy links the release page instead. See [App updates](docs/releases.md#app-updates).

See the [Windows run checklist](docs/windows-run-checklist.md) for launcher shortcuts and manual verification.

## Build and test

The current version is **0.1.0**. CI builds and tests Windows packages on pull
requests and `main`; pushing a matching `v0.1.0` tag publishes a GitHub Release
with an installer, portable ZIP and checksums. See [Releases](docs/releases.md)
for version bumps and publishing commands.

Run these commands from the repository root with Rust and Cargo. The Linux tests use Poppler's `pdftotext` for PDF extraction when PDFium is unavailable.

```sh
cargo build --workspace --locked
cargo test --workspace --locked
```

The tests include a checked-in reference-vector fixture. The model comparison runs when the default model is installed.

## Try search from the terminal

```sh
cargo run --locked -p kbach-cli -- index demo/corpus --no-embed
cargo run --locked -p kbach-cli -- search demo/corpus "travel policy" --no-meaning
cargo run --locked -p kbach-cli -- --help
```

For meaning search, install the default Granite R1 107M ONNX model and its `tokenizer.json`, then index without `--no-embed`. The CLI prints download commands if the files are missing. On Linux the default model directory is `~/.cache/kbach-rs/models/granite-r1-107m/`. Set `KBACH_MODEL` to point to a model elsewhere, with its tokenizer beside it.

## Package for Windows

On Linux, install `cargo-xwin`, `curl`, `unzip`, and `zip`, and install the default model as above. From the repository root run:

```sh
./scripts/package-windows.sh
```

The script creates `dist/kbach-search-windows-x64.zip` with the launcher, ONNX Runtime with DirectML support, PDFium, and fonts. The same staged folder, `dist/kbach-search-windows-x64/`, feeds the offline setup installer. With NSIS (`makensis`) installed the script also writes `dist/kbach-search-windows-x64-setup.exe`; build only the installer from an existing staging folder with `./scripts/package-windows-installer.sh`. See [Windows installer](docs/windows-installer.md) for install, uninstall, and signing notes.

## Repository layout

- [kbach-search/](kbach-search/) contains the Slint desktop launcher and document previews.
- [kbach-core/](kbach-core/) handles extraction, indexing, and search for both entry points.
- [kbach-cli/](kbach-cli/) provides the `kbach-rs` command for terminal use and evaluation.
- [demo/corpus/](demo/corpus/) contains sample Khmer and English documents.
- [docs/](docs/) contains design decisions and verification records.
