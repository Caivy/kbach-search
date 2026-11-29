# IBM Granite embedding models: fit for a Khmer + English local search app

Research date: 2026-11-29. Scope: primary sources only (Hugging Face model cards, IBM blog/arXiv, llama.cpp GitHub PRs and releases, MMTEB/MTEB). Where a fact could not be confirmed from a primary source, it is marked **unconfirmed**. Every fact carries a source ID; full URLs are in the Sources list at the end.

Current app context: EmbeddingGemma 2, 768-d, mean pooling, llama-cpp-2, CPU now, Vulkan wanted with CPU fallback. Hardware target: laptop with RTX 2050 (4 GB) and Intel Iris Xe.

---

## 1. Current Granite embedding models

Collection listing (names, params, updated dates) [S5]. Specs from each card or paper as noted.

| Model (repo ID) | Params | Dim | Max seq | Architecture | License | Release / date | Pooling | Prompts | Matryoshka |
|---|---|---|---|---|---|---|---|---|---|
| `ibm-granite/granite-embedding-311m-multilingual-r2` | 311M (about 110M non-embedding "active" per blog table) [S1][S3] | 768 [S1] | 32,768 [S1] | ModernBERT, 22 layers, 262K vocab (Gemma 3 tokenizer) [S1][S3][S4] | Apache 2.0 [S1] | Apr 29, 2026 (card); blog May 14, 2026; arXiv 2605.13521 May 13, 2026 [S1][S3][S4] | CLS (card example takes `[:,0]`, then L2 normalize) [S1] | None stated; plain `.encode()` [S1][S3] | 768, 512, 384, 256, 128 [S1]. Blog lists 512/384/256/128 only [S3] |
| `ibm-granite/granite-embedding-97m-multilingual-r2` | 97M (about 28M non-embedding per blog) [S2][S3] | 384 [S2] | 32,768 [S2] | ModernBERT, 12 layers, pruned from the 311M model; 180K vocab from a pruned GPT-OSS tokenizer [S2][S3][S4] | Apache 2.0 [S2] | Apr 29, 2026 [S2][S5] | CLS [S2] | None [S2] | None [S2] |
| `ibm-granite/granite-embedding-english-r2` | 149M [S6] | 768 [S6] | 8,192 [S6] | ModernBERT, 22 layers [S6] | Apache 2.0 [S6] | Aug 15, 2025 [S6] | First-token output (`[:,0]`), so CLS-style; not stated explicitly [S6] | None [S6] | Not mentioned [S6] |
| `ibm-granite/granite-embedding-small-english-r2` | 47.7M [S5] | 384 [S6] | 8,192 [S6] | ModernBERT, 12 layers [S6] | Apache 2.0 (collection/repo) [S8] | Aug 2025 (card); updated Jan 21 per collection [S5][S6] | Same as English R2 (inferred) | None | Not mentioned |
| `ibm-granite/granite-embedding-reranker-english-r2` | 0.1B [S5] | Not an embedding model (text ranking) | — | ModernBERT-based reranker [S5] | — | Nov 6, 2025 [S5] | — | — | — |
| `ibm-granite/granite-embedding-278m-multilingual` (R1) | About 278M [S5] | Unconfirmed (believed 768) | Unconfirmed (believed 512) | XLM-RoBERTa per the R2 blog's description of R1 [S3]; card not readable | Apache 2.0 per R1 abstract [S9] | Aug 19, 2025 [S5] | CLS, per comment in GitHub README [S8] | Unconfirmed | Unconfirmed |
| `ibm-granite/granite-embedding-107m-multilingual` (R1) | About 107M [S5] | Unconfirmed | Unconfirmed | Unconfirmed (believed XLM-R) | Apache 2.0 per R1 abstract [S9] | Aug 19, 2025 [S5] | Unconfirmed | — | — |
| `ibm-granite/granite-embedding-125m-english` / `30m-english` (R1) | 125M / 30.3M [S5] | Unconfirmed | Unconfirmed | Unconfirmed (R1 English models) | Apache 2.0 [S9] | Aug 2025 [S5] | Unconfirmed | — | — |
| `ibm-granite/granite-embedding-748m-vision-r2` | 748M [S5] | 768 single vector (Matryoshka); 128 per-token multi-vector [S5] | 2,048 [S5] | Vision retriever, [CLS] pooling for single vector [S5] | Not checked | Listed as Nov 30, 2026 [S5] | CLS | — | Yes [S5] |

Notes:
- The collection page is the only place that lists all text models together [S5]. The vision model date (Nov 30, 2026) is after today's date and conflicts with its "updated 3 days ago" listing, so treat it as unreliable.
- The R1 "278m" card could not be read; the fetch returned only navigation [S10]. R1 dimensions and max length are unconfirmed.
- The GitHub README has a comment saying the 278M model uses CLS pooling [S8]. The R2 English card's example comment also names a different model, so that comment is not fully reliable [S6].

---

## 2. Language coverage

- **Khmer is on the enhanced-support list.** The R2 multilingual card lists 52 languages with enhanced support and quotes Khmer (km) in the list: "Khmer (km), Korean (ko), Latvian (lv)" [S1]. The full list is in Appendix B of the arXiv paper [S4]. The text includes Albanian through Vietnamese, with Khmer, Thai, and Vietnamese all present [S4][S3].
- The encoder was pretrained on text in **200+ languages**. The 52 languages get retrieval pairs and cross-lingual training, plus programming code [S1][S3].
- **Burmese and Lao are not listed** [S3][S4].
- **English-only:** English R2 and small English R2 are English-only [S6].
- **Tokenizer:** The 311M model uses the Gemma 3 tokenizer (262K vocab). The 97M model uses a pruned GPT-OSS tokenizer (about 200K to 180K tokens) [S4]. Whether either tokenizer covers the Khmer script is **unconfirmed**; no primary source states it. Test it directly by checking token counts and `[UNK]` rates on Khmer text.
- **Khmer retrieval scores: none found.** The R2 paper's per-language MIRACL table (Table 11) covers 18 languages, without Khmer [S4]. The paper does not report Belebele, per-language MMTEB, or MLQA for Khmer [S4]. The MMTEB paper describes low-resource coverage but was not checked for `km` scores [S23]. The MTEB leaderboard can be filtered by `khm`/`km` for Retrieval, but I could not read it [S23].
- **Aggregate numbers that do exist:** Belebele and MLQA (cross-lingual, not Khmer-specific): 311M R2 scores 66.5 and 67.1; 97M R2 scores 52.9 and 60.5 [S3]. The blog says the 97M model trails R1 on Belebele [S3].

---

## 3. llama.cpp and GGUF support

**Status: supported in llama.cpp since June 2026, by way of the ModernBERT path.**

- **Initial Granite embedding support (Dec 22, 2025):** PR #15641 was merged as "Granite Embedding support." It is ModernBERT without `head.norm`, so other ModernBERT models would not run [S11][S14].
- **Full ModernBERT (Feb 19, 2026):** PR #18330 was merged. It adds rank pooling for ModernBERT reranking, mean pooling before the classifier head, and a sliding-window fix (first layer must be dense; RoPE theta 160,000 on global layers) [S12]. Whether it handles `head.norm`, and the exact HF architecture class names, are **unconfirmed** from the PR page [S12].
- **R2 multilingual support (June 2, 2026):** PR #22716 "Adding support for the granite multilingual embeddings R2" was merged by CISC [S13]. It adds:
  - The 97M model's SwiGLU FFN. It writes `<arch>.hidden_activation` to GGUF when `config.json` has that field, and ModernBERT selects the FFN op from it (default GeGLU) [S13].
  - Converter entries for both R2 models [S14].
  - A pre-tokenization regex update (includes `\p{M}`) [S13].
  - Verification: the 97M model's cosine similarity against sentence-transformers was about 0.78–0.88 without the branch and above 0.99999 with it, on three queries in BF16 [S13].
- **Architecture string:** the GGUF architecture name is `modern-bert` [S13]. The HF architecture class in `convert_hf_to_gguf.py` is **unconfirmed**. I fetched the raw converter, but its registrations live in the `conversion/` package and were not in that file [S15].
- **Converter:** `convert_hf_to_gguf.py` covers the R2 models via PR #22716 [S13][S14]. The IBM card says the models are "compatible with vLLM and llama.cpp (GGUF)" [S1][S4]. The 311M card says to convert the model yourself [S1]. The 97M card says the same [S2].
- **Ready GGUFs:** Community-only; no official IBM GGUF repo was found.
  - `SandLogicTechnologies/granite-embedding-311m-multilingual-r2-GGUF`: IQ4_NL (232 MB card / 243 MB listing), IQ4_XS, Q6_K. No Q8_0 or F16 [S20]. Their card lists `llama serve -hf ... --embeddings` [S20]. Build and conversion details are not stated [S20].
  - `mykor/granite-embedding-311m-multilingual-r2-GGUF`: exists, not checked [S20 via search].
  - Older 278M R1 GGUFs exist, such as bartowski, lmstudio-community, and hongkeon; these are not R2 models [search only].
- **Ollama:** The 311M card says Ollama does not yet support ModernBERT models [S1][S2].
- **Known pooling / CLS issues:** None found for R2 in the PRs or release notes. The PR tests compare embeddings against HF, not pooling type. Check that the converted model's pooling is CLS by comparing cosine against the HF reference.
- **Known risk: sequence length vs micro-batch.** A third-party issue reports that `embed()` on a ModernBERT GGUF with more than 512 tokens aborts when `n_ubatch` is 512 [search snippet; leehack/llamadart#607]. The encoder needs the full sequence in one ubatch. Set `n_ubatch` (and `n_batch`) to at least the chunk length. This was not confirmed in llama.cpp itself; it is a third-party report.

---

## 4. Comparison: EmbeddingGemma, EmbeddingGemma 2, multilingual-e5-small

Benchmarks are not always the same. Where both models are reported on the same benchmark, the numbers are compared below.

| Model | Params | Dim | Max seq | Pooling | Prompts | Languages (Khmer?) | MTEB Multilingual Retrieval (18 tasks) | Other reported |
|---|---|---|---|---|---|---|---|---|
| Granite 311M R2 | 311M [S1] | 768 | 32,768 | CLS [S1] | None | 52 enhanced (Khmer yes) [S4] | 65.2 [S1][S3] | Code 63.8; English Retrieval (v2) 52.6; LongEmbed 71.7; RaR-b 28.0 [S1]. Belebele 66.5, MLQA 67.1 [S3] |
| Granite 97M R2 | 97M [S2] | 384 | 32,768 | CLS [S2] | None | Same 52 (Khmer yes) [S2][S4] | 60.3 [S2][S3] | Code 60.4; English 50.1; LongEmbed 65.5 [S2]. Belebele 52.9, MLQA 60.5 [S3] |
| EmbeddingGemma 300M (v1) | ~300M [S17] | 768 [S17] | 2048 [S17] | Not stated on card [S17] | `task: search result \| query: ` / `title: … \| text: …` [S17] | "100+ languages"; Khmer not mentioned [S17] | 62.5 in IBM blog table [S3]. Card: MTEB Multilingual v2 mean-task 61.15 (different aggregate) [S17] | Code 68.76; English v2 69.67 [S17] |
| EmbeddingGemma 2 | 740M total; 270M text tower [S18] | 768 [S18] | 8,192 [S18] | Not stated on card | Not confirmed in this extraction | "100+" (intro) and "over 140" (training data); Khmer not mentioned [S18] | MTEB Multilingual v2 mean-task 61.36 (card) [S18]. No Granite comparison in primary sources | Code 78.68; English v2 68.46 (truncation table only); MIEB, MMEB, MSEB, MAEB [S18] |
| multilingual-e5-small | Unconfirmed (about 118M, from memory) | Unconfirmed (believed 384) | Unconfirmed (believed 512) | Mean pooling per my knowledge; card fetch failed [S19] | "query:"/"passage:" believed required; not verified [S19] | Unconfirmed | 50.9 in IBM blog table [S3] | Not checked |

Quality:
- On MTEB Multilingual Retrieval, the 311M R2 scores 65.2 vs 62.5 for EmbeddingGemma-300m (IBM blog table) and 50.9 for multilingual-e5-small [S3]. These are IBM-run numbers and have not been independently verified.
- On MTEB Code, EmbeddingGemma-300m (68.76) beats Granite 311M R2 (63.8) [S1][S17].
- EmbeddingGemma 2 has a higher multilingual score than EmbeddingGemma 1 (61.36 vs 61.15) and a much higher code score (78.68 vs 68.76) [S18]. No Granite numbers exist for EmbeddingGemma 2 in primary sources, so a head-to-head is not possible from sources alone.

Speed and size:
- The only throughput numbers are on an H100 (not laptop hardware): 311M R2 1,828 docs/s at 512 tokens; 97M R2 2,534 docs/s (the prose says "nearly 2,900", which conflicts with the table) [S1][S2].
- English R2 reports 144 docs/s and small English R2 reports 199 docs/s. Hardware is not stated in the extraction [S6].
- No per-token CPU or Vulkan speed numbers exist for any model in primary sources. These must be measured.

---

## 5. GPU notes and memory

- **Vulkan / CUDA reports for Granite R2 in llama.cpp:** None found. PR #22716 tests on CPU, but the backends used are not named [S13]. PR #18330 tests used `-ngl 0` (CPU) [S12].
- **EmbeddingGemma 2 llama.cpp:** PR #30054 merged Oct 6, 2026. It adds the `gemma-embedding2` GGUF architecture, with weights at `ggml-org/embeddinggemma-2-GGUF`. No performance numbers are given. A reported vision/audio server bug (#30082) is closed, with no resolution noted [S16].
- **Float16 warning for EmbeddingGemma 2:** The card says "Do not use float16," because outputs become NaN or silently degraded [S18]. This matters for Vulkan fp16 kernels. Test EmbeddingGemma 2 on Vulkan with f32 or bf16 accumulation, and compare cosine against CPU output.
- **Memory (my arithmetic, not from sources):** Q8_0 is about 1.06 bytes/param, F16 is 2 bytes/param. Weights only:

| Model | Q8_0 | F16 |
|---|---|---|
| Granite 311M R2 | about 330 MB | about 620 MB (card's 16-bit baseline: 609 MB [S20]) |
| Granite 97M R2 | about 105 MB | about 195 MB |
| EmbeddingGemma 2 (740M total; text tower 270M) | Unconfirmed; text-only portion about 290 MB | Unconfirmed |

  Runtime memory adds activations and KV-cache for the batch. Both Granite models fit in 4 GB VRAM with room to spare. The bigger memory risk is the batch and sequence length, not the weights.

---

## 6. Recommendation

**Best fit for this app: `granite-embedding-311m-multilingual-r2`, tested as a candidate beside EmbeddingGemma 2, not as an outright replacement yet.**

Reasons:
- Its 768-d output matches the current index, so you can A/B on the same vector store without re-architecting. Matryoshka lets you test 512/384/256 if the index grows [S1].
- Khmer is on its enhanced-support list [S1][S4]. It has the best reported MTEB Multilingual Retrieval number among the models here [S3].
- It is Apache 2.0 [S1] and fits comfortably on the RTX 2050 at Q8_0 or F16.
- llama.cpp support exists in master since June 2, 2026 [S13][S14], so CPU and Vulkan can be tested with the normal path.

Use `granite-embedding-97m-multilingual-r2` only if CPU latency is the constraint. It drops to 384-d, which means re-indexing, and its Belebele and retrieval scores are lower [S2][S3].

Keep EmbeddingGemma 2 as the baseline. It is 740M with a 270M text tower, has a larger max context than EmbeddingGemma 1 (8,192), and has official llama.cpp support as of Oct 2026 [S16][S18].

**Verify first, before any swap:**
1. **Khmer retrieval on your own corpus.** No Khmer score exists in any primary source. Build a small Khmer + English query/passage set from your documents and compare Granite 311M R2, EmbeddingGemma 2, and multilingual-e5-small on recall@k.
2. **GGUF correctness.** Convert the model yourself with `convert_hf_to_gguf.py` from a llama.cpp build at or after b9481. Check cosine similarity against the HF reference (aim for > 0.999, as PR #22716 showed), and confirm pooling is CLS.
3. **Khmer tokenization.** Count tokens and `[UNK]` rates on Khmer text for the Gemma 3 tokenizer and for EmbeddingGemma 2. Check the 512-token and 8k/32k chunking.
4. **Batch size.** Set `n_ubatch`/`n_batch` to the chunk length to avoid the > 512-token abort reported in third-party bindings [search snippet].
5. **Vulkan vs CPU.** Compare Vulkan output against CPU output for both models. Check the EmbeddingGemma 2 float16 warning [S18]. Measure docs/s per backend on the RTX 2050 and Iris Xe.

---

## Sources

- **S1** IBM Granite 311M multilingual R2 model card: https://huggingface.co/ibm-granite/granite-embedding-311m-multilingual-r2
- **S2** IBM Granite 97M multilingual R2 model card: https://huggingface.co/ibm-granite/granite-embedding-97m-multilingual-r2
- **S3** IBM Granite Embedding Multilingual R2 blog (May 14, 2026): https://huggingface.co/blog/ibm-granite/granite-embedding-multilingual-r2
- **S4** Granite Embedding Multilingual R2 Models, arXiv 2605.13521: https://arxiv.org/abs/2605.13521 (HTML v2: https://arxiv.org/html/2605.13521v2)
- **S5** IBM Granite Embedding collection: https://huggingface.co/collections/ibm-granite/granite-embedding
- **S6** IBM Granite English R2 model card: https://huggingface.co/ibm-granite/granite-embedding-english-r2
- **S8** IBM granite-embedding-models GitHub README: https://github.com/ibm-granite/granite-embedding-models
- **S9** Granite Embedding Models (R1), arXiv 2502.20204: https://arxiv.org/abs/2502.20204
- **S10** IBM Granite 278M multilingual card (not readable; navigation only): https://huggingface.co/ibm-granite/granite-embedding-278m-multilingual
- **S11** llama.cpp PR #15641 "Modern Bert Support" (merged Dec 22, 2025): https://github.com/ggml-org/llama.cpp/pull/15641
- **S12** llama.cpp PR #18330 "full modern bert support" (merged Feb 19, 2026): https://github.com/ggml-org/llama.cpp/pull/18330
- **S13** llama.cpp PR #22716 "granite multilingual embeddings R2" (merged Jun 2, 2026): https://github.com/ggml-org/llama.cpp/pull/22716
- **S14** llama.cpp release b9481 notes: https://newreleases.io/project/github/ggml-org/llama.cpp/release/b9481
- **S15** llama.cpp convert_hf_to_gguf.py (raw; registrations not in this file): https://raw.githubusercontent.com/ggml-org/llama.cpp/master/convert_hf_to_gguf.py
- **S16** llama.cpp PR #30054 "support embeddinggemma2" (merged Oct 6, 2026): https://github.com/ggml-org/llama.cpp/pull/30054
- **S17** Google EmbeddingGemma 300M model card: https://huggingface.co/google/embeddinggemma-300m
- **S18** EmbeddingGemma 2 model card (Google's ai.google.dev URL redirects here): https://gemma.ai/models/embeddinggemma/model-card-v2/ (redirect from https://ai.google.dev/gemma/docs/embeddinggemma/model_card_2)
- **S19** intfloat multilingual-e5-small model card (fetch returned navigation only; specs unconfirmed): https://huggingface.co/intfloat/multilingual-e5-small
- **S20** Community GGUF, SandLogic granite-embedding-311m-multilingual-r2 (not an IBM repo): https://huggingface.co/SandLogicTechnologies/granite-embedding-311m-multilingual-r2-GGUF
- **S21** MMTEB paper, arXiv 2502.13595 (search only; not read for Khmer scores): https://arxiv.org/abs/2502.13595
- **S22** llamadart issue #607, ModernBERT embed abort above n_ubatch 512 (search snippet only; third-party bindings): https://github.com/leehack/llamadart/issues/607
- **S23** MTEB leaderboard (not readable in this session; filter by language km/khm): https://huggingface.co/spaces/mteb/leaderboard

## Not confirmed (summary)

- Any Khmer-specific retrieval score for Granite, EmbeddingGemma, or e5-small (none found in primary sources).
- Whether either Granite R2 tokenizer covers the Khmer script well.
- R1 278M/107M and 125M/30M card details (dims, max length, architecture class).
- multilingual-e5-small specs from a primary source (the card fetch returned navigation only).
- The exact HF architecture class string registered in `convert_hf_to_gguf.py`.
- Whether llama.cpp ModernBERT handles `head.norm` for the R2 models.
- Vulkan or CUDA behavior for any Granite embedding model in llama.cpp.
- Per-token speed on laptop CPU or Vulkan for any of these models.
- EmbeddingGemma 2 Granite comparison numbers (none in primary sources).
- The EmbeddingGemma 2 pooling method (not stated on its card in the extraction).
