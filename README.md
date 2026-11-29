# kbach-search — local Khmer/English document search (MVP)

CLI that indexes a folder of `.txt .md .docx .xlsx .pdf` and finds files by **exact identifier / filename**,
**partial Khmer text**, or **meaning** (embeddings, cross-language). Everything runs locally on CPU.

## Setup (≈3.5 GB incl. model downloads; CPU torch only)
```bash
uv venv --python 3.12 .venv
uv pip install --python .venv/bin/python --index-url https://download.pytorch.org/whl/cpu torch torchvision
uv pip install --python .venv/bin/python -r requirements.txt
# PDF text uses poppler's `pdftotext` when installed (strongly recommended for Khmer PDFs)
```
`torchvision` is required only because EmbeddingGemma 2's processor imports it, even for text-only use.
Demo PDFs are rendered with `chromium` if present (else `fpdf2`).

## Commands (run from this folder; `PY=.venv/bin/python`)
```bash
PY=.venv/bin/python
$PY -m kbach seed demo/corpus                    # write the 10-file bilingual demo corpus
$PY -m kbach index demo/corpus --models khm      # scan + extract + embed; prints cache path, per-file status, errors
$PY -m kbach index demo/corpus --models e5,gemma # add the other models (all|dual|none also accepted)
$PY -m kbach search demo/corpus "INV-2025-0042"                # default --models dual (= khm + gemma, RRF fused)
$PY -m kbach search demo/corpus "house rental agreement" --models gemma
$PY -m kbach search demo/corpus "សន្យាជួល" --models khm --no-lexical
$PY -m kbach report  <folder>                    # file/status/error report from the cache
$PY -m kbach extract <folder>                    # dump extracted passages + locations
$PY -m kbach eval-extract demo/corpus            # extraction checks, independent of search
$PY -m kbach eval demo/corpus [--no-lexical] [--verbose]   # labeled retrieval eval, all model modes
$PY -m kbach scores demo/corpus                  # best cosine per model per labeled query
```
Own folder: `index /path/to/docs --models khm`, then `search /path/to/docs "query"`. Unchanged files are not
re-extracted (size+mtime, then sha256); embeddings are cached by hash of the model input text.
Cache: `~/.cache/kbach/<hash-of-folder>/` (`manifest.json`, `emb_<model>.npz`); override with `--cache` or `KBACH_CACHE`.

## What it does
* **Extraction** (`kbach/extract.py`): txt paragraphs; docx paragraphs *and tables* (row passages as `header: value | …`,
  merged cells de-duplicated); xlsx per sheet, header row repeated into every row passage, text cells kept verbatim
  (leading zeros); pdf per page. Every passage keeps a location (`page 2`, `table 1 row 3`, `sheet 'X' row 7`).
  Failures (corrupt, encrypted, empty/scanned, legacy `.doc/.xls`) are reported, and unreadable files stay findable by filename.
* **Normalization** (`kbach/textnorm.py`): NFC, casefold, drop ZWSP/BOM/word-joiner, and drop whitespace *between Khmer
  characters* (PDF extractors insert stray spaces). Display text is never altered. Khmer digits are not folded to ASCII.
* **Lexical, pinned above semantic**: exact identifier or exact filename (tier 5) > filename prefix (4) > filename/content
  substring, incl. mid-word Khmer (3). Plain linear scan (no SQLite/FTS yet).
* **Semantic**: each passage (and the filename itself) is embedded; file score = best passage cosine. Models:
  | key | model | prompts (from model card) |
  |---|---|---|
  | `khm` | `alphaedge-ai/multilingual-e5-small-khm-32768` (34M, vocab-trimmed) | `query: ` / `passage: ` |
  | `e5` | `intfloat/multilingual-e5-small` (118M) | `query: ` / `passage: ` |
  | `gemma` | `google/embeddinggemma-2` (Apache-2.0; text-only load, 768-d, 270M) | `task: search result \| query: ` / `title: {filename} \| text: ` (verified identical to the model's own `SearchQuery`/`Document` prompts) |
* **Dual fusion**: reciprocal-rank fusion (k=60) over file-level rankings of the selected models.
* **Abstention**: a model contributes only if its top file is a z-score outlier (z ≥ 1.5) among all files; identifier-shaped
  queries (`INV-2031-9999`) never fall back to embeddings. So absent queries return nothing.

## Demo eval (25 labeled queries over 10 files, top-1 correct; absent = empty result)
Hybrid (lexical pinning on):
```
category      n  lexical  khm  e5  gemma  dual(khm+gemma)  all3
exact         5     5      5    5    5        5             5
prefix        3     3      3    3    3        3             3
substring     2     2      2    2    2        2             2
zwsp          1     1      1    1    1        1             1
meaning_km    3     0      1    1    3        3             3
en_to_km      4     0      3    3    4        3             3
km_to_en      4     0      1    1    0        1             1
absent        3     3      3    3    3        3             3
TOTAL        25    14     19   19   21       21            21     MRR(non-absent): lex .500, khm .736, e5 .736, gemma .818, dual .833
```
Semantic only (`--no-lexical`): khm 16, e5 16, gemma 19, dual 19, lexical 3 (of 25). Extraction checks: 15/15.

## Honest caveats
* Demo is tiny and hand-written by an LLM, not by Khmer speakers; the z≥1.5 gate was calibrated on these same queries,
  so the "absent 3/3" is optimistic. Treat all numbers as smoke-test evidence, not a benchmark.
* `khm` and `e5` produced **bit-identical vectors** on every input tried (trimming keeps weights for retained tokens), so
  their rows are equal here; the trimmed model's win is size/memory (34M vs 118M params), not quality. Differences could
  appear only for text containing tokens dropped from the 32,768-token vocab.
* **pypdf garbles shaped Khmer PDFs** (control chars); poppler's `pdftotext` is near-correct but adds spaces inside words.
  Matching tolerates that; embeddings see the raw spaced text. No OCR for scanned pages.
* Weakest area: Khmer→English meaning queries (1/4 best).
* Not implemented: legacy `.doc/.xls`, OCR, ICU word segmentation, SQLite FTS, live folder watching, UI.
