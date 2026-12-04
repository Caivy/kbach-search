# Whole drives are scanned with a directory walk, not the NTFS master file table

Search locations can be whole drives, so the first scan may meet a million or more files. We walk directories in parallel (skipping excluded folders; ADR 0008 replaced the skipping of unchanged folders) instead of reading the NTFS master file table and USN journal the way "Everything" does, because the MFT route needs administrator rights and an elevation prompt, and works only on NTFS, while kbach-search must run as a normal user on any drive, including exFAT/FAT32 USB drives. The cost is a first scan of minutes, not seconds, on a large `C:`.

## Consequences

- Indexes are keyed by volume serial number, not drive letter, so a re-lettered removable drive keeps its index.
- Every file is findable by filename; only `.docx .xlsx .txt .md` and SpreadsheetML files up to 20 MB get text and meaning vectors.
