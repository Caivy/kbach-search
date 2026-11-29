# kbach-search core and CLI

Local Khmer/English filename, keyword and meaning search. This Cargo workspace contains
`kbach-core` (extraction, normalization, indexing, search, embedding and evaluation)
and `kbach-cli` (the `kbach-rs` binary, terminal live search and JSON server).

Build/test from this directory with `cargo build --release` and `cargo test --release`.
Linux PDF extraction needs Poppler's `pdftotext`.

Meaning search uses IBM Granite Embedding R2 97m fp32 ONNX, empty prompts,
CLS pooling, 384 dimensions, L2 normalization and a 512-token limit.
Missing files print download commands. The Linux default is
`~/.cache/kbach-rs/models/granite-r2/{model.onnx,tokenizer.json}`.
Override the ONNX path with `KBACH_MODEL` or `--model`; tokenizer.json belongs beside it.
ONNX Runtime is downloaded by the ort build. Linux uses CPU.
The core's `directml` feature enables Windows DirectML adapter 0 with CPU fallback;
`Embedder::load_with_cpu` can force CPU and `device` reports the selected provider.
Windows provider execution and adapter naming still require Windows verification.

```sh
target/release/kbach-rs index ../demo/corpus
target/release/kbach-rs eval ../demo/corpus --verbose
target/release/kbach-rs index ../testing-document
target/release/kbach-rs search ../testing-document "direct debit consent" --top 3
target/release/kbach-rs live ../testing-document
```

Other subcommands: `report`, `extract`, `eval-extract`, `serve`.
Search supports `--no-meaning`, `--rank digup|rrf`, `--gate` (default 1.5), `--top`, `--json`.
Index supports `--no-embed` and `--all-vectors`. Global `--db` overrides the SQLite path;
`KBACH_RS_CACHE` overrides the cache base. The first pass embeds at most 40 passages
per file; deferred passages remain keyword-searchable.
Model and tokenizer SHA-256 hashes plus embedding settings form the fingerprint.
Old Gemma indexes must be reindexed; vectors from different fingerprints are never mixed.

Regenerate reference vectors with
`../.venv/bin/python scripts/make_ref_vectors.py`.
The model comparison runs when the downloaded model is present and requires cosine > 0.99.

Phase A evaluation scored **17/25** (keyword **14/25**) at the unchanged default gate.
This misses the required 19/25, so development stops before phases B/C.
See [verification](/home/nang/Documents/personal/proj/kbach-search/docs/verification/phase-a.md)
for category scores, eight query results, timings and remaining limits.
The previous Gemma baseline was 21/25, with testing-document indexing in
5 min 38 s and 3.3 passages/s (1,118 vectors at 256 tokens).
