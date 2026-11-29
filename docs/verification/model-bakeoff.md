# Model bakeoff

Recommend **granite-r1-107m**, now the registry default. It is the smallest candidate
meeting the ≥19/25 bar, scores **22/25** with keyword-only **14/25**, and indexes at
**20.4 passages/s**. R2 311m scores better (24/25) but is about 8× slower (2.5/s),
with about 3× the ONNX download. R1 gains five correct meaning queries over R2 97m
(9/11 versus 4/11), satisfying ADR 0002's condition for considering R1 despite
Khmer not being on its advertised language list. The smaller 97m model fails the
bar at 18/25. Gemma 2 reaches 20/25 at 2.0 passages/s and is larger than R1.

| Model | Params (text) | Dim | ONNX MiB | Demo total | Exact / prefix / substring / ZWSP | Khmer / English→Khmer / Khmer→English | Keyword-only | Absent correct | CPU passages/s | Khmer re-test top-1: debit / licence / sales |
| --- | ---: | ---: | ---: | ---: | --- | --- | ---: | ---: | ---: | --- |
| granite-r2-97m | 97m | 384 | 371.9 | 18/25 | 5/5 / 3/3 / 2/2 / 1/1 | 2/3 / 1/4 / 1/4 | 14/25 | 3/3 | 8.0 | empty / empty / empty |
| granite-r2-97m-no-filename | 97m | 384 | 371.9 | 17/25 | 5/5 / 3/3 / 2/2 / 1/1 | 2/3 / 1/4 / 1/4 | 14/25 | 2/3 | — | not repeated (control) |
| granite-r2-311m | 311m | 768 | 1189.4 | 24/25 | 5/5 / 3/3 / 2/2 / 1/1 | 3/3 / 4/4 / 4/4 | 14/25 | 2/3 | 2.5 | 1.txt / Eula.txt / empty |
| granite-r1-107m | 107m | 384 | 407.7 | 22/25 | 5/5 / 3/3 / 2/2 / 1/1 | 2/3 / 4/4 / 3/4 | 14/25 | 2/3 | 20.4 | កហង្.txt / Eula.txt / empty |
| gemma | 270m | 768 | 1034.3 | 20/25 | 5/5 / 3/3 / 2/2 / 1/1 | 3/3 / 4/4 / 0/4 | 14/25 | 2/3 | 2.0 | កហង្.txt / empty / empty |

![Demo accuracy](bakeoff/demo-accuracy.svg)

All candidates use the existing f16 vector storage unchanged. They run fp32 through ONNX Runtime CPU with `KBACH_THREADS=16` (all
available logical CPUs, Intel Core i5-12500H). Each final measurement uses a fresh
database, sequentially, after reference checks finish. Model download and model
load are excluded from passages/s; scan/extraction and model load are separately
recorded in each index log. Same 512-token cap, first-pass 40-vector/file budget,
1,800-character passages, DigUp ranking and **gate 1.5** throughout. No per-model
ranking or gate tuning. Deferred passages remain keyword searchable.

The demo has 25 labeled queries. Per-category counts below are DigUp top-1;
absent correct means no result. RRF is also in each verbose log but is not used
to select the model. Python columns in those logs are historical data, not new
Python retrieval results. The testing-document index has 32 readable files,
12,672 passages, 1,118 first-pass vectors and 11,554 deferred passages.

## Final validation

`cargo test --release` passes (7 unit tests plus the default model reference test).
A rebuilt CLI with no `--model-id` selects R1 and reproduces **22/25** with
keyword-only **14/25**; see [default-model eval](bakeoff/default-eval.txt).
The Rust runtime is `ort` 2.0.0-rc.12 with its bundled CPU ONNX Runtime 1.24.2;
Python package versions are recorded separately.

## Numerical correctness

Every candidate passes single and batched ONNX comparisons against fp32 CPU
sentence-transformers: seven Khmer/English strings, worst cosine **1.00000**
(required > 0.99). Reference inputs and full-precision vectors are in `bakeoff/`.
Gety's ONNX-only repo has no PyTorch checkpoint; R1 is compared to its upstream
`ibm-granite/granite-embedding-107m-multilingual` checkpoint. Gemma compares to
`google/embeddinggemma-2`.

Gemma 2 exists as `onnx-community/embeddinggemma-2-ONNX`, so the older 300m fallback
was unnecessary. Its text graph includes the learned 512→768 projection, mean
pooling and L2 normalization; use `sentence_embedding` directly. Empty image,
video and audio features are passed for text-only inference. No extra dense
layer is applied. Only the 270m text backbone is loaded into ORT (740m is the
full multimodal model); ONNX size includes `model.onnx_data`. External weights
are included in the fingerprint. ORT rejects external-data symlinks outside the
model directory; the local cache uses a hard link for that file.

## Filename control and prompts

All candidates embed the actual filename, including extension, with each content
passage. Granite configs specify empty prompts: content is `{filename}\n{text}`.
The filename passage embeds the filename alone. Gemma keeps its card templates
`title: {filename} | text: {text}` and `task: search result | query: {q}`.
The generic `--without-filename` control is fingerprinted and reproduces Phase A:
Granite 97m gets **17/25**, versus **18/25** with filenames. The gain is the absent
category (2/3 → 3/3); its meaning-category counts do not improve.

## Sources and reproducibility

The registry records repository, ONNX/tokenizer paths, pooling, query/document
templates, dimensions, token cap and the output/empty-feature contract. A single
Embedder code path serves all models. Index/search use the selected spec and
refuse incompatible fingerprints. Model choice is `--model-id`; `--model` and
`KBACH_MODEL` still override local paths.

Primary configs and the Gemma card are saved with the logs. Sources:
[IBM R2 97m](https://huggingface.co/ibm-granite/granite-embedding-97m-multilingual-r2),
[IBM R2 311m](https://huggingface.co/ibm-granite/granite-embedding-311m-multilingual-r2),
[Gety R1](https://huggingface.co/gety-ai/granite-embedding-107m-multilingual-onnx),
[Gemma 2 ONNX](https://huggingface.co/onnx-community/embeddinggemma-2-ONNX).

Run `python scripts/model_bakeoff.py` from kbach-rs after downloading the registry
models. Optional positional model ids select a subset. It writes raw logs under
`docs/verification/bakeoff/` and fresh databases under a printed temporary path.
To reproduce reference checks, run `../.venv/bin/python scripts/make_ref_vectors.py
--repo <upstream> --output <ref.json>`, then `KBACH_REF_MODEL=<id>
KBACH_REF_FILE=<absolute-ref.json> KBACH_THREADS=16 cargo test --release --test
ref_vectors -- --nocapture`. Python package versions and machine details are
recorded beside the logs.

Initial integration attempts are retained for audit: Gety lacked PyTorch weights,
Gemma empty tensors required ORT's allocator API, and its external-data symlink
was rejected. Corrected passing logs are `granite-r1-107m-reference-retry.txt` and
`gemma-reference-final.txt`; both R2 models pass in their `*-reference.txt` logs.
The interrupted 311m index log is not a throughput measurement. An early 97m
without-filename testing-document run is retained but not used for selection.

No Phase B or C work was started. Windows DirectML remains unverified; this is
a CPU-only model selection. The larger models change download size and indexing
latency; the demo alone does not establish quality on arbitrary drives.

## Selection limits

R1's two missed meaning queries are the Khmer rental paraphrase and Khmer→English
road maintenance query. Its absent false positive is `យន្តហោះចម្បាំង`, returning
`វិក្កយបត្រ-ខែមករា.txt`. The gate remains 1.5; no attempt was made to tune away this
false positive. All candidates still return an empty result for the Khmer sales
report re-test. These are recorded limitations, not reasons to silently change ranking.

Every candidate's English filename, Khmer fragment, English debit, English licence
and English sales re-tests return relevant files. The top filenames and all three
results, scores, match sources and timings are in the eight-query logs. The Khmer
fragment `កហ` returns `កហង្.txt` first for all candidates.


## Raw evidence

- **granite-r2-97m:** [demo index](bakeoff/granite-r2-97m-demo-corpus-index.txt), [verbose eval](bakeoff/granite-r2-97m-eval.txt), [fresh CPU index](bakeoff/granite-r2-97m-testing-document-index.txt), [eight re-test queries](bakeoff/granite-r2-97m-queries.txt).
- **granite-r2-97m-no-filename:** [demo index](bakeoff/granite-r2-97m-no-filename-demo-corpus-index.txt), [verbose eval](bakeoff/granite-r2-97m-no-filename-eval.txt).
- **granite-r2-311m:** [demo index](bakeoff/granite-r2-311m-demo-corpus-index.txt), [verbose eval](bakeoff/granite-r2-311m-eval.txt), [fresh CPU index](bakeoff/granite-r2-311m-testing-document-index.txt), [eight re-test queries](bakeoff/granite-r2-311m-queries.txt).
- **granite-r1-107m:** [demo index](bakeoff/granite-r1-107m-demo-corpus-index.txt), [verbose eval](bakeoff/granite-r1-107m-eval.txt), [fresh CPU index](bakeoff/granite-r1-107m-testing-document-index.txt), [eight re-test queries](bakeoff/granite-r1-107m-queries.txt).
- **gemma:** [demo index](bakeoff/gemma-demo-corpus-index.txt), [verbose eval](bakeoff/gemma-eval.txt), [fresh CPU index](bakeoff/gemma-testing-document-index.txt), [eight re-test queries](bakeoff/gemma-queries.txt).

[Release tests](bakeoff/tests.txt), [fingerprints](bakeoff/fingerprints.json), [machine](bakeoff/machine.json), [Python versions](bakeoff/python-versions.json).
