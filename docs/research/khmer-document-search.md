# Finding a document from a few Khmer characters

A user remembers part of an invoice title, a spreadsheet reference, or what a letter was about. The product should return a file they recognize and show where the match occurred. Start with local search over folders the user selects. This is a deployment assumption for the first prototype. The ranking design also applies to shared folders if results and snippets respect each user's access.

## Three queries that should behave differently

| What the user types | Example target | Expected behavior |
| --- | --- | --- |
| `វិក្ក` | `វិក្កយបត្រ ខែមករា.pdf` (January invoice) | Suggest the filename while the word is incomplete. If several invoices match, show the folder and month. |
| `INV-2025-0042` | A reference in an Excel cell | Put the file containing that exact reference above files with similar numbers. Show the sheet and matching row. |
| `ប្រាក់ខែ` (salary) | A workbook titled `បញ្ជីបៀវត្ស` (payroll register) | Try meaning-based retrieval when the words differ. Show evidence from the workbook so the user can judge the suggestion. |

These are proposed acceptance examples. Have Cambodian users supply their own wording before tuning the ranking.

## What DigUp and Gety contribute

**DigUp** is a working reference for combining local semantic and keyword search over selected folders. It indexes PDFs by page and lets a user open the matching page. Borrow that interaction for scans and extend it to spreadsheet rows. Its published evaluations cover English, Bengali, and Arabic. Its README flags limitations in exact-word search for scripts without spaces and lists legacy Word extraction as a platform difference on Windows and Linux. Reproduce the Khmer fragment and legacy DOC cases on the intended operating system before adopting its indexing code. The repository code carries the MIT license. [DigUp repository](https://github.com/ARahim3/DigUp), [DigUp license](https://github.com/ARahim3/DigUp/blob/main/LICENSE)

**Gety** offers an on-device reference for installing models and searching local files. Its public Hugging Face catalog provides three distinct candidates. The product documentation and model cards reviewed supply no Khmer file-retrieval evaluation. [Gety product](https://gety.ai/), [Gety quick start](https://docs.gety.ai/getting-started), [Gety model catalog](https://huggingface.co/gety-ai)

| Model | Published evidence | Decision for this application |
| --- | --- | --- |
| Gety Embed v0 | MIT-licensed fine-tune of multilingual E5-small for local search. The card offers a 112 MB quantized ONNX model. [Model card](https://huggingface.co/gety-ai/gety-embed-v0) | Compare with its parent on the same Khmer passages. The smaller download makes a laptop trial practical. Local-search tuning alone leaves Khmer quality unresolved. |
| Granite Embedding 107M multilingual ONNX | Apache-2.0. Khmer is absent from the card's 12 listed languages. [Model card](https://huggingface.co/gety-ai/granite-embedding-107m-multilingual-onnx) | Prioritize models with explicit Khmer evidence. |
| Gety OCR v0 | The public model page supplies no Khmer evaluation or clear license grant. [Model page](https://huggingface.co/gety-ai/gety-ocr-v0) | Start the scan baseline with Tesseract. Confirm redistribution rights and test Khmer pages before considering Gety's OCR weights. |

## Make the files searchable

Start with DOC, DOCX, XLS, XLSX, and PDF fixtures. Apache Tika documents parsers for legacy Office, Office Open XML, and PDF. Use it to establish text coverage. Check the output against the visible document before choosing a parser for each format. A plain-text export can lose the relationship between a column heading and a value. [Apache Tika supported formats](https://tika.apache.org/3.2.3/formats.html)

Index Word sections with their headings, PDF pages with their page numbers, and spreadsheet row groups with the sheet name and repeated column headers. Preserve display strings such as leading-zero invoice numbers. Keep the original path and a location on each passage. Rank files by their strongest passage and show one result per file to avoid filling the list with rows from the same workbook.

Try native PDF text first. For a page that yields empty or visibly garbled text, compare a rendered-page OCR result with a human transcription. Tesseract publishes Khmer language data under the code `khm`. Include mixed Khmer and English scans in the trial. Keep OCR text marked as such, and let users open the original page. Password-protected or unreadable files can still appear by filename with an indexing status. [Tesseract language data](https://tesseract-ocr.github.io/tessdoc/Data-Files-in-different-versions.html)

## Retrieve literal matches as the user types

Khmer text can run across word boundaries without spaces. ICU provides a Khmer word dictionary. Keep the original text for display and exact lookup. Build a second representation for recall using consistent Unicode normalization at indexing and query time. Test variants with optional zero-width spaces and Khmer versus Arabic digits in a separate lookup field. Preserve vowel signs and subscripts. Keep offsets back to the original so highlights cover whole grapheme clusters. [ICU boundary analysis](https://unicode-org.github.io/icu/userguide/boundaryanalysis/), [W3C Khmer script resources](https://www.w3.org/TR/khmr-lreq/)

Use SQLite for the local baseline. Index full filenames and identifiers for equality, and ordered filenames for prefix lookup. Index ICU word tokens with a tokenizer that preserves complete Khmer tokens, then use FTS5 prefix queries and BM25 to rank passages. Add a trigram index for fragments inside words that segmentation misses. SQLite's trigram full-text queries need at least three Unicode characters. For shorter input, search filename and word prefixes directly and cap the suggestions. Test intermediate input states on a Khmer keyboard. [SQLite FTS5 prefix, tokenizer, and ranking reference](https://www.sqlite.org/fts5.html)

Reserve the first positions for exact full filenames and exact identifiers. Next rank title phrases, prefixes, and matching body passages. A common word anywhere in a long PDF has little identifying power. For meaningful queries, combine lexical and embedding candidate lists by reciprocal rank, then group by file. Keep exact identifiers out of fuzzy correction. Offer related results below literal hits when the fragment is ambiguous.

## Decide whether semantic search earns its cost

Use multilingual E5-small as a reproducible local comparator. Its model card specifies 384-dimensional embeddings, separate query and passage prefixes even for non-English inputs, and a 512-token limit. Embed a headed passage at index time and the query at search time. A whole workbook can exceed that limit and bury the one useful row. Treat Khmer office-file retrieval quality as an open question. [Multilingual E5-small model card](https://huggingface.co/intfloat/multilingual-e5-small)

## Free Hugging Face models for Khmer search

**First trial: BAAI's BGE-M3 (MIT).** A Khmer telecom-document study compared three dense retrieval models. BGE-M3 performed best: a passage from the correct file appeared in the top three for 70% of questions, while a correct evidence passage appeared for 28.5%. The file metric directly addresses the product goal. The lower passage score matters if the interface promises to open the relevant page. The study used questions about telecom documents, so measure unfinished queries and office files separately. [BGE-M3 model and license](https://huggingface.co/BAAI/bge-m3), [Khmer retrieval study](https://arxiv.org/html/2605.22099v1)

**Regional comparator: AI Singapore's SEA-LION-E5-Embedding-600M.** The publisher explicitly lists Khmer among its optimized languages, provides downloadable weights under MIT, and documents semantic search as an intended use. Local inference requires no paid API. The model maps a passage to 1,024 numbers and accepts up to 512 tokens, so index a PDF page in smaller passages when needed. Precompute passage embeddings when files change. At search time, encode the user's phrase once and retrieve passages close to it. The publisher evaluates on SEA-BED, which includes Khmer. That regional benchmark does not establish performance on incomplete Khmer words or Cambodian spreadsheets. [Publisher's model card and weights](https://huggingface.co/aisingapore/SEA-LION-E5-Embedding-600M), [SEA-Embedding paper](https://arxiv.org/abs/2606.03027)

| Other downloadable model | Where it fits in the trial |
| --- | --- |
| Khmer-trimmed E5-small, MIT | The publisher reduced the parent from 117.7 million to 34.2 million parameters by pruning its vocabulary. This is a candidate for memory-constrained laptops. The card gives no Khmer retrieval score. Compare mixed-language queries with its untrimmed parent. [Model card](https://huggingface.co/alphaedge-ai/multilingual-e5-small-khm-32768) |
| Khmer Legal XLM-R Retriever, GPL-3.0 | Consider for a collection of Cambodian statutes. The author reports 51.42% Recall@5 on 200 human questions and 99.32% on 148 held-out titles in a Civil Code and Criminal Code study. The gap is a reason to score remembered titles separately from descriptions. The figures concern legal provisions. They do not estimate the chance of finding a payroll workbook. [Publisher's model card](https://huggingface.co/mengchheanglong/khmer-legal-xlmr-retriever) |
| Qwen3-Embedding-khm-32768, Apache-2.0 | The publisher trimmed the vocabulary of Qwen3-Embedding-0.6B for Khmer and reports a 20.44% size reduction. Treat that as a size claim. Test mixed Khmer-English names and identifiers before preferring it over SEA-LION. [Publisher's model card](https://huggingface.co/alphaedge-ai/Qwen3-Embedding-khm-32768) |
| Multilingual E5-small, MIT | Use the smaller 384-dimensional model as the laptop baseline. Compare search quality, memory use, and time to first results against SEA-LION on the same hardware. [Publisher's model card](https://huggingface.co/intfloat/multilingual-e5-small) |

**Why keep prefix search?** KSE-Web compared retrieval methods on about 3,000 Khmer web documents and 300 manually reviewed queries, with partially human-verified relevance labels. Character n-gram BM25 ranked first overall, hybrid search came close, and dense retrieval alone scored lower. This supports keeping character matching as a baseline. The paper did not evaluate the office-file typing workflow proposed here. [KSE-Web study](https://arxiv.org/abs/2608.21365)

For the first model trial, compare the same local index with semantic suggestions off, with BGE-M3, with Khmer-trimmed E5-small, and with SEA-LION. Hold extraction and passage boundaries fixed. Record cases where a semantic match recovers the right file below a different filename, alongside cases where it distracts from a literal match. Downloads and local compute still consume disk space, memory, and power even when the model has no per-query fee.

## Measure file finding before choosing a model

Ask Khmer-speaking participants to pick real files in a consented collection and type what they remember before seeing the filename. Record the intended file, acceptable alternatives, the sequence of typed prefixes, and the relevant page or row. Include similar monthly reports, ambiguous fragments, mixed-script identifiers, typos, scans, and queries whose target is absent. Hold out whole document families when tuning so adjacent months do not leak into the final comparison.

Run the same queries on filename search, the full lexical baseline, and lexical plus semantic search. Report exact-query first-place success, target-in-first-five by prefix length, and first-five success on paraphrases. For absent targets, count misleading suggestions. Record keystrokes until the target first appears and 95th-percentile query latency on a representative laptop, with its corpus size and warm or cold index state. Inspect missing text separately from ranking errors by checking whether the expected passage entered the index.

Keep semantic retrieval only if it recovers additional held-out paraphrases while preserving exact-file and exact-ID ordering. Select OCR using both transcription errors and the number of intended files recovered. These are decision criteria for a pilot. No retrieval or OCR accuracy was measured for this report.
