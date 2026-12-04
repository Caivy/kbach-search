# Every file is findable by name

This reverses ADR 0004. The directory walk lists every file again, whatever its type, so a file name typed into the launcher finds the file. Only documents get their text read: extraction already treats a type it cannot read as name-only (`content_kind` in `kbach-core/src/index.rs`). `DOCUMENT_EXTENSIONS` is gone, and `CACHE_VERSION` went to 3, so cached listings are read again on the next scan.

A user searched for a voice recording, `URecorder_20260711_092219.m4a`, by its exact name and got no result. Listary found it at once. Audio, video, design files (`.psd`, `.ai`, `.prproj`), archives and installers were all invisible, and these are files the people we build for look for by name every day.

On that user's drives, with the default excluded folders, listing every file gives 290,730 files instead of 63,329: C: 62,611 (32,283 documents), D: 228,119 (31,046 documents). Most of the extra files are source code, game assets and files with no extension. That is about 4.6 times the rows, a size SQLite and the name search handle well.

## Considered options

- Keep the document list and add media and design types to it. Rejected: every missing type would be another report like this one, and a person searching by an exact name expects to find the file, as Listary and Everything do.
- Make the file types a setting. Still deferred.

## Consequences

- Filename queries can return programs, code and cache files. Filename matches still rank above content matches. If those files crowd out documents, rank documents above them rather than hiding them again.
- An index kept inside its own search location (as the tests and a CLI database next to a folder can be) skips its own database files.
- The first scan after upgrading reads every directory again.
