# Meaning search is an optional download, off by default

The Granite R1 107m model (ADR 0002) is no longer in the installer or the portable ZIP. Meaning search is off until the user switches on **Options › General › Find documents by meaning**. Then the app downloads `model.onnx` and `tokenizer.json`, 424 MB together, into `%LOCALAPPDATA%\kbach-search\models\granite-r1-107m\` and indexes again so the passages get embedded. The files are pinned by URL (the Hugging Face revision the bakeoff measured), size and SHA-256 in `kbach-core/src/model_download.rs`. The download goes through Windows' own `curl.exe` into `<name>.part`, resumes after a cancel, a quit or a dropped connection, and is renamed into place only after its hash matches. Switching meaning search off cancels a running download, stops meaning queries, frees the loaded model, and indexes again without the embedder. **Remove model** deletes the files.

The users we build for mostly search for words they know: a phrase from a Khmer document, a student's name, part of a file name. Keyword search answers all of those, and it already ranks above meaning results. On the labeled demo eval, meaning search changed nothing for exact, prefix, substring and ZWSP queries (11/11 either way). It won all of its 8 extra correct answers on paraphrase and cross-language queries that were written to need it. It also let one absent query return a false positive. It sees only text, so it does nothing for images, which are found by file name alone. Bundling it cost every user about 450 MB of download and disk, and every index run CPU time for embedding, for a feature most of them would rarely use.

## Considered options

- Keep it bundled and on. Rejected for the cost above.
- Remove meaning search. Rejected for now: cross-language search (an English query finding a Khmer document, and the other way round) is the one thing keyword search cannot do, and some users need it. Opt-in keeps it available for them. Whether to remove it entirely is still open, to be decided by how often meaning-only results are opened on real drives.
- Download with a Rust HTTP client such as `ureq`. Rejected: a TLS stack in the binary to fetch two files. `curl.exe` ships with Windows 10 1803 and later.

## Consequences

- Config has `meaning_search`, default `false`. Configs written before it load with meaning search off, also after an upgrade. Upgrading removes the old bundled `models\` folder (the installer deletes what the previous manifest owned). Users who relied on meaning search switch it on once and download the model again.
- With meaning search off, passages stay `pending`. Switching it on later embeds them in the next index run without extracting the files again.
- `model_path()` still prefers a model beside the executable, so development builds and `KBACH_MODEL` behave as before.
- `curl.exe` does not read the Windows proxy settings. A user behind an authenticating proxy sees the download fail with curl's reason in Options.
