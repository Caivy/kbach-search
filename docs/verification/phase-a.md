# Phase A: Granite R2 core swap

Phase A fails the retrieval acceptance bar: **17/25**, below 19/25.
Keyword remains **14/25**. Default gate remains 1.5. No threshold tuning,
quantized model experiment, Phase B or Phase C was performed.

## Demo evaluation

| Category | Keyword | DigUp | RRF |
| --- | ---: | ---: | ---: |
| Exact | 5/5 | 5/5 | 5/5 |
| Prefix | 3/3 | 3/3 | 3/3 |
| Substring | 2/2 | 2/2 | 2/2 |
| Zero-width spaces | 1/1 | 1/1 | 1/1 |
| Khmer meaning | 0/3 | 2/3 | 2/3 |
| English to Khmer | 0/4 | 1/4 | 1/4 |
| Khmer to English | 0/4 | 1/4 | 1/4 |
| Absent | 3/3 | 2/3 | 2/3 |
| Total | 14/25 | 17/25 | 17/25 |

[Verbose evaluation](phase-a-eval.txt). Python columns in that log are
historical Gemma baseline data, not newly run Python evaluation.
[Release tests](phase-a-tests.txt): all pass; worst fp32 sentence-transformers
reference cosine rounds to 1.00000 for batched and single calls.

## Model and implementation

IBM's [prompt configuration](https://huggingface.co/ibm-granite/granite-embedding-97m-multilingual-r2/blob/main/config_sentence_transformers.json)
specifies empty query/document prompts; its
[pooling configuration](https://huggingface.co/ibm-granite/granite-embedding-97m-multilingual-r2/blob/main/1_Pooling/config.json)
specifies CLS. Document title wrappers were removed to honor the empty prompts.
Inputs truncate to 512 tokens, including special tokens; output is 384-dimensional
and L2-normalized. The Python fixture explicitly uses fp32 on CPU.

Fingerprint:

```
granite-r2-97m|sha256:68e592b160673d30250824c1116bc6ab33f70efb22b97c9e1d7ce1e69c1c9d70|tokenizer:4f2842d568e2724370aec203652a42ac783c7937f8347a1a2cc7506d71f1582f|cls|l2|dim384|maxtok512|prompts-empty
```

Fingerprints hash both model and tokenizer, and include pooling, dimension,
normalization, truncation and prompt policy; the device is excluded.
Reindex clears incompatible done vectors and rebuilds them.
Meaning search refuses a mismatched fingerprint even when old vector dimensions
were skipped by the loader. Keyword search remains available.

## Scope and limits

- Core owns extraction, normalization, index, search, embedding and eval; CLI owns
  terminal live UI and subcommands. No app crate was added in Phase A.
- Linux CPU was verified. Windows DirectML is behind `directml`, selects adapter 0
  and falls back to CPU on session creation failure. Device currently reports
  `DirectML adapter 0`, not the hardware name; hardware naming and Windows execution
  remain unverified and must be completed before the app reports its final label.
- `Embedder::load_with_cpu` exposes CPU forcing at the library boundary.
- ONNX inputs run one sequence at a time to avoid padding waste.
- Windows model default uses LOCALAPPDATA/kbach-search/models/granite-r2.
  Linux preserves the existing cache base and puts Granite files in models/granite-r2.
- No meaning-gate tuning was attempted after observing the below-bar result.

## Fresh CPU index

Used a new database at /tmp/kbach-phase-a-initial.sqlite, not an incremental run.
Four ONNX CPU threads, fp32, 512-token limit. Model download excluded.

| Measurement | Granite R2 | Previous Gemma baseline |
| --- | ---: | ---: |
| Total wall time | 199.334 s | 338 s |
| Scan/extraction | 4.65 s | 3.3 s |
| Model load | 1.13 s | — |
| Embedding | 193.51 s | 334 s |
| Throughput | 5.8 passages/s | 3.3 passages/s |
| Embedded passages | 1,118 | 1,118 |
| Deferred passages | 11,554 | 11,554 |

32 readable files, 12,672 content passages, zero errors; 8,806 unsupported files.
Total wall time improves by about 41%; throughput improves about 76%, with the
new token cap twice the old cap. No int8 fallback was warranted.
[Index log](phase-a-index.txt).

## Eight re-test queries

Top results at default settings, top 3 requested. Full ordered results, match
sources, scores and timing are in [the query log](phase-a-query-results.txt).

| Query | Top result |
| --- | --- |
| factory use ABA.xlsx | factory use ABA.xlsx |
| កហ | កហង្.txt |
| direct debit consent | 1.txt, then កហង្.txt |
| software license terms | Autorun/Eula.txt, then Autoruns/Eula.txt |
| sales orders | Sale Report 2018/2019/January-2019 (1).xls |
| ការអនុញ្ញាតឱ្យកាត់ប្រាក់ពីគណនី | no results |
| លក្ខខណ្ឌប្រើប្រាស់កម្មវិធី | no results |
| របាយការណ៍លក់ | no results |

## Commits

- 0ca24492751bdb564e4b3ba34ce674a64d98cfcc — verified workspace and ONNX core swap.
- This report and its raw evidence are committed separately after the completed query run.
