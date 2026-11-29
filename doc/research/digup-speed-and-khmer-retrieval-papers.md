# DigUp's speed, and Nimol Thuon's Khmer retrieval research

Date: 2026-11-28. Sources: DigUp at commit `dc2651a` (2026-10-27), read directly. Paper research done by a
Haiku 5.5 sub-agent; the KSE-Web numbers were re-checked against the repo README.

## Part 1: How DigUp is fast and efficient

DigUp (https://github.com/ARahim3/DigUp, Swift + llama.cpp, Tauri shell on Windows/Linux) is a local semantic
file search over text, images, audio and video. It uses **one** model, EmbeddingGemma 2, the same one `kbach`
uses as `gemma`. Its speed comes from engineering choices, not a different model.

### 1. One SQLite file holds everything, and there is no vector database
- Tables: `files` (with `device, inode` index), `segments` (one row per passage, `vec` BLOB), and an FTS5
  table `fts(name, body, original UNINDEXED)` (`Sources/DigUpKit/IndexStore.swift`).
- `PRAGMA journal_mode=WAL; synchronous=NORMAL; mmap_size=1 GiB` (`Database.swift`).
- Vectors are stored as **float16**, 768 × 2 B = 1.5 KB each. 20k vectors ≈ 30 MB in RAM.
- Search is a **brute-force matrix–vector product**: the whole float16 matrix sits in memory, is converted to
  float32 1,024 rows at a time, and multiplied with `vDSP_mmul`/BLAS (`Searcher.score`, `Vectors.swift`).
  For tens of thousands of passages that takes a few milliseconds, so ANN indexes aren't worth it.
- **kbach today:** `manifest.json` + `.npz` float32, a Python linear scan for lexical matches, and the whole
  manifest re-parsed per run. Moving to SQLite + FTS + float16 matrix is the single biggest win.

### 2. The model process stays warm while the user types
- `digup search-service` is a long-lived helper: index open, query encoder loaded. Requests are JSON lines over
  stdin/stdout (`Sources/digup/SearchService.swift`).
- **`embed_ahead`**: the UI sends the partial query on every keystroke, so by the time typing pauses the query
  vector is usually cached. While typing, it runs **keyword-only** (`meaning:false`), which is instant.
- The search helper holds only the text half of the model (~250 MB) and quits after 10 idle minutes. Vectors are
  loaded lazily (`Searcher(loadVectors:false)`), so the idle app stays small.
- **kbach today:** every CLI call reloads torch, the model and all vectors (seconds). A resident process is a
  prerequisite for search-as-you-type.

### 3. The model runs through llama.cpp with 8-bit GGUF weights, not PyTorch
- ggml-org's Q8_0 GGUF of EmbeddingGemma 2, mean pooling, threads = all logical cores, Metal/Vulkan where
  faster (`Sources/LlamaRuntime/LlamaEmbedder.swift`).
- They patched llama.cpp (`scripts/llama.cpp-no-logits.patch`) so an embedding context doesn't reserve logits:
  with Gemma's 262k vocabulary that was **1 MiB of floats per token** wasted on every encode.
- A reference-vector test (cosine ≥ 0.999 vs the bf16 reference) gates every llama.cpp upgrade, and the index
  stores a model/settings fingerprint so vectors from different builds are never mixed.
- **kbach today:** CPU PyTorch fp32 via sentence-transformers, ~3.5 GB install. The Q8 GGUF via `llama-cpp-python`
  or a llama.cpp server would cut install size, RAM and per-passage latency. Re-validate with our eval first.

### 4. Indexing overlaps reading and embedding, and does the useful files first
- Extraction runs **one batch ahead** on a second thread while the model embeds the current batch
  (`Indexer.swift`).
- Order: newest files first. Long PDFs get pages 1–30 in the first pass, and long docs get 40 passages. The rest
  is filled in later, 30 at a time, so a big folder becomes searchable within minutes.
- A file watcher re-reads only changed files (size + mtime; moves detected by inode). There is no periodic rescan.
- A watchdog kills a runaway extractor and skips the file. Costs per file kind are measured to show ETAs.

### 5. It skips embeddings when they would only add noise
- `SearchText.hasWords`: text where letters are < 20% of non-space characters (data dumps, number tables) gets
  **keyword search only**, no vector. One 970k-char numeric `.txt` would otherwise have been 607 vectors.
- `hasProse`: stubs with fewer than 4 words get no vector, because short text collapses to the model's generic
  centre and wins vague queries.
- Passages are ~1,800 characters, not one per paragraph or row.
- **Directly relevant:** `testing-document/factory use ABA.xlsx` produced 2,207 passages, mostly numeric rows.
  That's where most of our 3,494-passage embedding time went. Grouping rows into ~1,800-char chunks and skipping
  numeric ones would shrink this by an order of magnitude.

### 6. Ranking: z-score meaning plus word coverage, not rank fusion
`Searcher.search`:
- Meaning: cosine → z-score per query (centred per modality, one shared deviation, floor 0.02). A file counts
  only if its best segment has **z ≥ 2.0**. We use the same idea at 1.5.
- Words: FTS5 BM25. `coverage` = share of query terms found anywhere in the file. A file qualifies with
  coverage ≥ 0.5.
- Score = `1.0·max(z,0) + 2.0·coverage^1.5`. For ID-like queries (digits + letters, or ≥ 4 digits) it is
  `0.5·z + 4.0·coverage^1.5`.
- They measured this against reciprocal-rank fusion: **R@1 0.88 vs 0.73** (synthetic) and 0.86 vs 0.82 (real).
  RRF discards match strength. kbach's `dual` mode uses RRF (k = 60), so this is worth trying.
- Results scoring under 50% of the top hit fold into "weaker matches" (26 → 5.7 shown per query, no expected
  answer lost).
- A word not in the index as typed (≥ 3 letters) is retried as a prefix, so results don't vanish mid-typing.

### 7. What DigUp does *not* do well for Khmer, verified
DigUp's FTS tokenizer is `unicode61` (`categories 'L* N* Co M*'`), which splits on spaces and punctuation. Khmer
writes words without spaces, so a whole phrase becomes one token. Tested with SQLite 3.54:

| Query vs text `កិច្ចសន្យាជួលផ្ទះ` | unicode61 | trigram |
|---|---|---|
| whole run `កិច្ចសន្យាជួលផ្ទះ` | match | match |
| prefix `កិច្ច*` | match | match |
| mid-word `សន្យាជួល` | **no match** | match |

Its `inflects()` prefix rule covers only Indic (U+0900–0DFF) and Arabic, not Khmer (U+1780–17FF). Its PDF
glyph-order check is Bengali/Devanagari-only. So **copying DigUp's keyword layer as-is would break kbach's
partial-Khmer search**, which works today because of the substring scan.

**Fix:** SQLite FTS5 `tokenize='trigram'` (SQLite ≥ 3.34) gives indexed substring search with no Khmer
segmentation. It also matches Thuon's finding below that character n-grams are the strongest Khmer retriever.
Trigram needs ≥ 3 code points, so 1–2 code-point queries (e.g. `កហ`, 2 code points) still need a fallback:
filename prefix scan or `LIKE`.

## Part 2: Nimol Thuon's Khmer AI research

Haiku 5.5 sub-agent, primary sources: arXiv, GitHub `back-kh`, HF `Backkh`, https://back-kh.github.io/.
Google Scholar, Semantic Scholar, ACL Anthology and IEEE were not checked directly. **No released model
weights, Khmer word segmenter, tokenizer or OCR engine by Thuon were found.**

### KSE-Web (2026), the one that matters for kbach
- *KSE-Web: An Analysis of Hybrid Retrieval and LLM-Assisted Query Expansion for Low-Resource Khmer Semantic
  Search*, Nimol Thuon (sole author), ICDAR 2026 (DALL workshop), Vienna. arXiv 2608.21365;
  HAL https://hal.science/hal-05672989/.
- Code: https://github.com/back-kh/Khmer-Semantic-Search (MIT). Data: https://huggingface.co/datasets/Backkh/KSE-Web3K
  (about 3,000 Khmer web docs, 300 queries, silver labels; **CC BY-NC-ND 4.0**).
- Results (verified against the repo README):

  | Method | Recall@10 | nDCG@10 |
  |---|---|---|
  | Character n-gram BM25, no word segmentation | **0.943** | **0.876** |
  | Hybrid BM25 + dense (equal-weight score fusion) | 0.929 | 0.871 |
  | Dense only, `multilingual-e5-small` | 0.563 | 0.523 |
  | Hybrid + Qwen2.5-3B query expansion | 0.868 | 0.788 |

- Takeaways for kbach:
  1. **Character n-gram lexical search beats the embedding model** for Khmer→Khmer retrieval. It is the
     baseline to beat, not a fallback. Trigram FTS5 (Part 1 §7) is the cheap way to get it.
  2. Dense E5-small alone is weak on Khmer (0.56 R@10). This agrees with our `khm` results.
  3. **LLM query expansion hurt.** Don't add it to interpret partial Khmer queries without an eval showing a gain.
- Caveats: silver labels partly built from BM25 candidate pools, which favours BM25. Base E5-small, not
  EmbeddingGemma 2 or the alphaedge Khmer trim. No Khmer↔English evaluation. The license blocks redistribution.
  Fine for private evaluation.

### Other papers

| Paper | Year / venue | Relevance |
|---|---|---|
| KSW: Khmer Stop-Word dictionary for keyword extraction (Thuon, Zhang, Thuon), arXiv 2405.17390, https://github.com/back-kh/KSWv2-Khmer-Stop-Word-based-Dictionary-for-Keyword-Extraction | 2024 | Khmer stop-word list for query/term weighting (like DigUp's Bengali/Arabic `stopwords`). Repo license not stated. |
| KSE: Khmer Semantic Search Engine, arXiv 2406.09320 | 2024 | Background: keyword dictionary + ontology + ranking. No metrics in the abstract. |
| KH-FUNSD: layout dataset for Khmer receipts/invoices/quotations (Thuon, Du), arXiv 2512.11849, https://github.com/back-kh/KH-FUNSD | APSIPA ASC 2025 | Could evaluate Khmer business-document extraction later. **Not downloadable yet** (email request). |
| Do MLLMs Really Understand Low-Resource Khmer Documents? (Thuon, Theang), arXiv 2608.28635 | ICPR 2026 (per author site, unverified) | Qwen3-VL-8B: 51.9% VQA accuracy; with Tesseract OCR 61.9%, PaddleOCR 61.6%. External OCR helps on Khmer forms. This measures VQA accuracy, not OCR error rate. |
| Palm-leaf manuscript work (PALM-SADA/KH-SADA, PalmLeaf-VQA arXiv 2609.31651, PALM-GAN, PALM-LAY, KhmerFormer, Angkorian-KSI) | 2022–2026 | Historical manuscripts. Not relevant to office documents. |

Only KSE-Web, KSW and KH-FUNSD were checked on arXiv/GitHub. The rest are from the author's publication list.

### Gaps against kbach's weak points
- Khmer word segmentation, Khmer PDF text-layer repair, Khmer↔English retrieval: **no Thuon work**.
- Khmer OCR for scanned PDFs: no Thuon engine. Tesseract (`khm` traineddata) and PaddleOCR are the tested options,
  but we need to benchmark them on our own scans.

## Recommended next steps for kbach (ordered)
1. **SQLite index**: `files`, `passages` (float16 `vec` BLOB), FTS5 **trigram** over normalized text +
   filenames. Keep the filename-prefix/short-query fallback. This replaces `manifest.json` and the linear scan.
2. **Chunk and skip**: ~1,800-char passages (group xlsx rows under their header), no vectors for numeric-only or
   < 4-word text. Re-run `testing-document`. Expect embedding time to drop several-fold.
3. **Ranking**: try DigUp's `z + 2·coverage^1.5` (ID queries `0.5·z + 4·coverage^1.5`) against our RRF on
   `kbach eval`. Use BM25 on trigrams for coverage/ordering.
4. **Resident search process** with keyword-only results while typing and `embed_ahead` on pause.
5. **llama.cpp Q8 GGUF** for EmbeddingGemma 2, gated by a reference-vector cosine ≥ 0.999 test and our eval.
6. **Eval data**: build a private Khmer eval from KSE-Web3K (non-commercial, no redistribution) to tune
   trigram BM25 vs Gemma vs hybrid on real Khmer text, beyond our 25 hand-written queries.
