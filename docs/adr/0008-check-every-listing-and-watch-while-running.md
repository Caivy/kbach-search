# Each launch checks every directory listing, and the running app watches for changes

This replaces the cache of unchanged folders described in ADR 0003. Each indexing run now lists every directory, and compares the size and modified time in each listing with the index. A file is opened only when those differ. While the app runs, `ReadDirectoryChangesW` watches each search location, and each settled batch of changes updates only the paths it names (`Index::update_paths` in `kbach-core/src/index.rs`, `kbach-search/src/watch.rs`).

We dropped the folder cache because it skipped real edits. On NTFS, editing a file in place does not change its parent folder's modified time, so a folder that looked unchanged could hold an edited file. On Windows a directory listing already carries each file's size and modified time, so checking every listing costs no extra file opens. Before this change a launch with a complete index restarted the count from zero, and every unchanged file was opened again: 59 s on the reporting user's drives. Now it costs one directory walk plus a comparison in memory.

The walk's cost depends on the disk cache. With the folders already cached, a walk of the user's D: (a hard disk, 230,328 files) takes 1 s, and C: (NVMe, 62,605 files) takes 0.4 s. On a cold cache, such as just after a reboot, D: takes 65 s of seeking. That time runs in the background: the existing index answers searches throughout, and the launcher shows "Checking for changes…" instead of a file count.

## Considered options

- Read the NTFS master file table and USN journal, as Everything does. Still rejected for the reasons in ADR 0003: it needs administrator rights and works only on NTFS.
- Start a full indexing run for each change the watcher sees. Rejected after trying it: programs write logs and caches all the time, so runs kept cancelling and restarting each other.

## Consequences

- A watched change reaches search about 1–4 s after it settles. Changes wait for 1 s of quiet, or 4 s at most while other changes keep coming.
- When Windows drops changes (its buffer overflowed), the watcher starts a full indexing run.
- New text found by a watched update gets its meaning vectors only on the next full run.
- Changes made while the app is not running are found by the next launch's check.
