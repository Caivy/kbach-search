# Index document types only, and rank filename matches above content matches

Superseded by [ADR 0007](0007-every-file-is-findable-by-name.md): every file is listed again.

kbach-search now lists only document and image files: office documents, text, PDF, web pages, and pictures. The list is `DOCUMENT_EXTENSIONS` in `kbach-core/src/config.rs`. Programs, libraries, logs, and caches are skipped while the drive is walked. This follows Gety, whose Settings list the same kinds of files. It reverses the ADR 0003 consequence that every file is findable by filename.

A whole `C:` holds hundreds of thousands of program files and a few tens of thousands of documents. Listing only documents makes the first walk and the name insert smaller. It also stops `.dll`, `.log`, and cache files from filling the results. Results keep Gety's order: a filename that contains the query, or every word of it, ranks above a file whose text contains the query. Text matches rank above meaning matches. When two results are otherwise equal, the newer file comes first.

## Considered options

- Keep every file and only reorder results. Rejected: non-document files would still cost a database row each and still appear for filename queries.
- Make the file types a setting, as Gety does. Deferred: a fixed list serves the people this is for. A setting can be added on top of `DOCUMENT_EXTENSIONS`.

## Consequences

- Existing indexes converge on the next scan. Files whose type left the list are no longer listed, so extraction removes their rows.
- The directory cache records `CACHE_VERSION`. Changing `DOCUMENT_EXTENSIONS` requires bumping `CACHE_VERSION`, so that cached listings are read again.
