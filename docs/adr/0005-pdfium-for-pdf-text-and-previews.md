# Read and preview PDFs with PDFium, loaded at run time

kbach-search reads PDF text and draws PDF previews with PDFium, through the `pdfium-render` crate. The library is not linked in. It is loaded when first needed: `pdfium.dll` next to `kbach-search.exe` on Windows, `libpdfium.so` from the system path on Linux, or the file `KBACH_PDFIUM` names. The Windows package ships `pdfium.dll` from bblanchon/pdfium-binaries release `chromium/8125`, the version `pdfium-render`'s `pdfium_8125` feature is written against. The code is `kbach-core/src/pdf.rs`.

Before this, PDF text came from poppler's `pdftotext`, which Windows does not have, so Windows indexed PDFs by filename only. PDFium is one library for both jobs: page text for the index, and page pictures with the query's words marked for the preview pane. Chromium uses it, it builds for Windows and Linux, and its text search returns the boxes the preview paints.

PDFium's own page text repeats Khmer syllables. PDF writers map every glyph of a shaped Khmer cluster back to the whole cluster, and PDFium reads each mapping. `Document::page_text` reads glyph by glyph and drops a glyph that repeats one of the last four on the same baseline while running backwards over the line. Poppler drops these repeats in a similar way. PDFium also puts a space wherever glyphs leave a gap, so a space it adds between two Khmer characters is dropped. On the demo corpus, both PDFs now give the same normalized text as `pdftotext`. With this text the labeled eval's `digup` ranking moved from 22/25 (MRR 0.909) to 23/25 (MRR 0.955): one more Khmer-to-English query finds its file. The `rrf` column stays at 22/25 but now lets one more absent query through.

## Considered options

- Ship poppler for Windows. Rejected: about 30 DLLs, and it gives no page pictures or match boxes for the preview.
- Link PDFium statically. Rejected: no maintained static build for MSVC. Loading at run time also lets the program run without the library.
- Render previews from extracted text only. Rejected: tables, layout and scanned pages are lost, and Gety shows the page itself.

## Consequences

- `pdftotext` remains only as a fallback when PDFium cannot be loaded on Linux. On Windows, a missing `pdfium.dll` makes each PDF an extraction error, and the file is still found by name.
- `EXTRACT_VERSION` is now 6, so existing indexes extract every file again on the next scan. Windows indexes gain PDF text. Every index gains `.pptx` slide text, located `slide N`.
- Previews render at most five pages: the matched page, one before it and three after it. Each page is at most 2,000 pixels on its longest side. To find a page when the result has no page location, the preview reads the text of at most 300 pages.
- PDFium calls are serialized by `pdfium-render`'s `thread_safe` feature, so PDFs are extracted one at a time even when other files are extracted in parallel.
- Moving to a newer PDFium release means changing the `pdfium_*` feature and the release in `scripts/package-windows.sh` together.
