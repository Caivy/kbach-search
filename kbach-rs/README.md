# kbach-rs

Local Khmer and English document search for Linux. Exact filenames and identifiers rank first. Keyword search matches substrings inside Khmer words, and optional EmbeddingGemma 2 vectors let a query retrieve text written in another language. Search and indexing run on the CPU.

## Setup

Build from this directory with a recent Rust toolchain, C/C++ compiler with OpenMP support, CMake, and libclang for bindgen. Install Poppler's `pdftotext` for PDF extraction. The build uses the local CPU's instruction set.

```sh
cargo build --release
cargo test --release
```

The default model is `~/.cache/kbach-rs/models/embeddinggemma-2-Q8_0.gguf`. If it's missing, running `index` prints the download command. Set `KBACH_MODEL` or pass `--model PATH` to use an existing model file elsewhere. Use the same model for indexing and querying; a search with a model whose fingerprint differs from the index's vectors stops with an error. The vector comparison test runs when the model is present.

The patched llama-cpp-2 and llama-cpp-sys-2 crates are under `vendor/`. Their upstream 0.1.161 release predates the GGUF's `gemma-embedding2` architecture, so the vendored build uses llama.cpp commit `cd959bae`. Run `scripts/vendor-llama.sh` if you need to regenerate the vendored sources. Allow roughly 550–570 MiB for the release target, 45 MiB for the vendor directory, and 310 MB for the model.

## Commands

```sh
BIN=target/release/kbach-rs
"$BIN" index ../testing-document
"$BIN" search ../testing-document 'factory use ABA.xlsx' --top 3
"$BIN" search ../testing-document 'កហ' --no-meaning
"$BIN" report ../testing-document
"$BIN" extract ../demo/corpus
"$BIN" index ../demo/corpus
"$BIN" eval-extract ../demo/corpus
"$BIN" eval ../demo/corpus --verbose
"$BIN" live ../testing-document
printf '%s\n' '{"q":"sales","meaning":false}' '{"q":"sales","embed_ahead":true}' '{"q":"sales","top":3}' \
  | "$BIN" serve ../testing-document --preload
```

- `index` scans for changes and resumes embedding. Use `--no-embed` to skip vector generation or `--all-vectors` to embed passages deferred by the first-pass budget. The SQLite index defaults to `~/.cache/kbach-rs/<folder-hash>/index.sqlite`. Use `--db PATH` for a custom database or `KBACH_RS_CACHE` for a different cache directory.
- `search` runs one query. `--no-meaning` uses keywords alone, `--top N` limits results, and `--gate Z` overrides the default meaning threshold of 1.5. `--rank digup` is the default and combines meaning with word coverage. `--rank rrf` uses the Python-style reciprocal-rank variant with the single Gemma model.
- `report` shows extraction and embedding counts and file errors. `extract` dumps passages and locations. `eval-extract` checks extraction and `eval` measures retrieval on labeled queries.
- `live` updates keyword results as you type and runs meaning search on Enter or after a 350 ms pause. Ctrl+U clears the query and Esc quits.
- `serve` reads JSON lines from stdin and returns one JSON reply per request after its initial ready line. `--preload` loads the model at startup, and `embed_ahead` computes and caches a query vector. Restart resident sessions after reindexing to refresh their in-memory file and vector data.

## Demo results

Top-1 accuracy on the 25-query, 10-file demo. A correct result for an absent query is an empty result list.

| Query type | Rust keyword | Rust DigUp | Rust RRF | Python lexical | Python Gemma | Python dual |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Exact | 5/5 | 5/5 | 5/5 | 5/5 | 5/5 | 5/5 |
| Prefix | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| Substring | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 | 2/2 |
| Zero-width spaces | 1/1 | 1/1 | 1/1 | 1/1 | 1/1 | 1/1 |
| Khmer meaning | 0/3 | 3/3 | 3/3 | 0/3 | 3/3 | 3/3 |
| English to Khmer | 0/4 | 4/4 | 4/4 | 0/4 | 4/4 | 3/4 |
| Khmer to English | 0/4 | 0/4 | 0/4 | 0/4 | 0/4 | 1/4 |
| Absent | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| **Total** | **14/25** | **21/25** | **21/25** | **14/25** | **21/25** | **21/25** |

Extraction passed 15/15 checks. The lowest cosine similarity between a Rust Q8_0 vector and the Python sentence-transformers fixture was 0.99934, above the 0.99 test threshold.

## Local corpus measurements

The initial `testing-document` run walked 8,838 files. It indexed 32 with zero errors and skipped 8,806 unsupported files, mostly images. The 32 include four `.xlsx` files, four `.txt` files, and 24 NetSuite `.xls` exports containing Excel 2003 SpreadsheetML XML. The Python MVP skipped those exports.

| Measurement | Result |
| --- | ---: |
| Content passages, chunk target 1,800 characters | 12,672 |
| Initial scan and extraction | 3.3 s |
| First-pass embeddings, capped at 256 tokens as in Python | 1,118 in 334 s (3.3 passages/s) |
| Deferred by the 40-vectors-per-file first-pass budget | 11,554 |
| Skipped as numeric or short | 0 |
| Total initial index time | 5 min 38 s |
| SQLite index size | 125 MiB |
| Verified incremental index, 32 unchanged, zero new vectors | 0.353 s wall |

Deferred passages remain keyword-searchable. Spreadsheet rows include `header: value` pairs, which kept the share of letters above the 20% threshold on this corpus. DigUp's numeric-passage filter therefore never fired.

The Python search matrix used 3,494 entries across its eight readable files, including eight filename entries; `factory use ABA.xlsx` alone produced 2,207 one-row passages. Rust makes 405 content passages for those eight files, 135 of them for that workbook. (An early Rust run counted 309; header detection later moved the NetSuite title rows into the sheet head that every chunk repeats, so the two `Sale Report` `.xlsx` files went from 12 to 26 and 80 to 162 chunks.)

The eight re-test queries, default settings (`search ../testing-document "<q>" --top 3`):

| Query | Top result | Why | Python MVP |
| --- | --- | --- | --- |
| `factory use ABA.xlsx` | `factory use ABA.xlsx` | exact filename | found |
| `កហ` | `កហង្.txt` | filename prefix (2-code-point fallback) | found |
| `direct debit consent` | `1.txt`, then `កហង្.txt` | meaning + words, z=4.06 | found |
| `software license terms` | `Autorun/Eula.txt` | content substring | found |
| `sales orders` | `Sale Report 2018/2017/April-20171.xlsx` | content substring | found |
| `ការអនុញ្ញាតឱ្យកាត់ប្រាក់ពីគណនី` | `កហង្.txt` (direct-debit CSV) | meaning, z=2.19 | missed |
| `លក្ខខណ្ឌប្រើប្រាស់កម្មវិធី` | no results | model miss (see Limits) | missed |
| `របាយការណ៍លក់` | no results | gate blocks it (see Limits) | missed |

An earlier embedding benchmark on the same 48 long inputs measured about 740 tokens/s for llama.cpp Q8_0 and 525 tokens/s for Python sentence-transformers fp32. The model costs roughly 0.27 GFLOP per token. Building with `target-cpu=native` gave a 1.2× speedup. Batch sizes from 512 to 4,096 tokens and pinning threads gave little benefit. Sixteen threads performed best on this machine.

`python3 scripts/latency.py ../testing-document` measured these medians over eight queries:

| Fresh process wall time | Resident keyword | Resident meaning, uncached | Resident meaning, cached |
| ---: | ---: | ---: | ---: |
| 370 ms | 2.41 ms | 28.1 ms | 2.9 ms |

In that run `serve --preload` opened the index in 9 ms and loaded the model in 287 ms. A fresh process spends about 300 ms of its ~370 ms loading the model and running the first embedding call (llama.cpp warm-up); `serve` and `live` pay that once at startup. Demo meaning queries took 23.4 ms median in-process.

## Limits

- Supports content extraction from `.docx`, `.xlsx`, `.pdf`, `.txt`, and `.md`, plus SpreadsheetML exports. Legacy binary `.doc` and `.ppt` are filename-only. PDFs use `pdftotext -layout`. Scanned pages require a separate OCR step.
- Normalization removes zero-width separators and gaps between Khmer characters. Rust uses lowercase where Python uses casefold, which gives different results for some non-Khmer letters such as ß.
- The per-file z-score threshold can suppress good meaning matches when the answer is most of the folder. For `របាយការណ៍លក់`, 26 of 32 files are sales reports and the leading reports had cosine around 0.78 but z around 0.6. The default threshold returned an empty list.
- Khmer-to-English meaning search is weak. For `លក្ខខណ្ឌប្រើប្រាស់កម្មវិធី`, the English license files were outside the top four even with the threshold disabled. The demo is tiny, LLM-written, and was used to calibrate the threshold.
