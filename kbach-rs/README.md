# kbach-search core and CLI

Local Khmer/English filename, keyword and meaning search. This Cargo workspace contains
`kbach-core` (extraction, normalization, indexing, search, embedding and evaluation)
and `kbach-cli` (the `kbach-rs` binary, terminal live search and JSON server).

Build/test from this directory with `cargo build --release` and `cargo test --release`.
Linux PDF extraction needs Poppler's `pdftotext`.

Meaning search defaults to Granite R1 107m fp32 ONNX from Gety (IBM checkpoint),
CLS pooling, 384 dimensions, L2 normalization and a 512-token limit. Documents
include filenames; query prompts are empty. The model bakeoff scored **22/25**
with keyword-only **14/25**, at **20.4 passages/s** on 16 CPU threads.
See [the bakeoff](../docs/verification/model-bakeoff.md) for every candidate and raw logs.
Missing files print download commands. The Linux default is
`~/.cache/kbach-rs/models/granite-r1-107m/{model.onnx,tokenizer.json}`.
Select a registry entry with `--model-id granite-r1-107m|granite-r2-97m|granite-r2-311m|gemma`.
Override its ONNX path with `KBACH_MODEL` or `--model`; tokenizer.json belongs beside it.
Gemma 2 also needs `model.onnx_data` beside its graph.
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
Global `--without-filename` is a fingerprinted evaluation control.
CPU threads default to all available cores; `KBACH_THREADS` overrides that count.
Index supports `--no-embed` and `--all-vectors`. Global `--db` overrides the SQLite path;
`KBACH_RS_CACHE` overrides the cache base. The first pass embeds at most 40 passages
per file; deferred passages remain keyword-searchable.
Model and tokenizer SHA-256 hashes plus embedding settings form the fingerprint.
Old Gemma indexes must be reindexed; vectors from different fingerprints are never mixed.

Regenerate reference vectors with
`../.venv/bin/python scripts/make_ref_vectors.py`.
The model comparison runs when the downloaded model is present and requires cosine > 0.99.

Phase A's 97m model missed the 19/25 bar. The subsequent model bakeoff selected
R1 107m; R2 311m remains available for higher accuracy at substantially lower CPU
throughput. No Phase B or C work is included. Windows DirectML remains unverified.
