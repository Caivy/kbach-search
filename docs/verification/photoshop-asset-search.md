# Photoshop asset search on Windows

December 4, 2026, using Photoshop 2024, Kbach's Windows debug build and the existing search locations. Listary's desktop process was stopped for the run. Photoshop's native **File → Open** started in an existing project folder. The target was the pinned `Graphic Design Asset` library and its `angkor wat` subfolder. The live index was ready with 293,842 files, including 11,036 under the asset library and all four files under `angkor wat`.

## Baseline

| Launcher query | Keyword worker time | Behavior |
| --- | ---: | --- |
| `angkor wat.jpg` | 4,790 ms first search, 294–320 ms on warm repeats | Unrelated recent rows stayed visible initially. The indexed JPEG eventually appeared. |
| `Graphic Design Asset` | 3,575 ms first search of this query, 1,745–1,792 ms on warm repeats | The exact folder appeared immediately as a recent item. Neither the library nor `angkor wat` had a standalone row in the live file index. |

The measurements are from the debug build's `search.keyword` span. The startup index check had finished. Meaning search was disabled. These are worker timings, with UI rendering and Photoshop loading measured separately when relevant.

## Live Photoshop Open workflow

Photoshop's native Open dialog was attached to the Kbach bar. A temporary loopback probe called the docked bar's existing query and row-pick handlers. Photoshop's interface independently confirmed the resulting folder and document. The probe exercised search and selection with the real library and index.

1. With `Graphic Design Asset` open in Explorer, Quick Switch listed it as a folder. Picking that row moved Photoshop's existing Open dialog into the library.
2. From inside the library, `angkor wat` returned eight file rows after the search settled, including `angkor wat.jpg`. The folder itself never appeared in those rows.
3. The exact `angkor wat.jpg` query returned the target in a warm 346 ms observation. Picking the result opened the JPEG in Photoshop. Its document title confirmed the open.

## Themed assets

| Query in Photoshop Open | Worker time | Observed result |
| --- | ---: | --- |
| `water festival` from another folder | 2,332 ms | Five of eight results were outside the asset library. The first three were outside project PSDs. |
| `water festival` from inside the Water Festival folder | 603 ms | The same eight results in the same order. Three results were descendants of the current folder, at positions 4, 5 and 8. |
| `water festival stick.png` inside Water Festival | 553 ms | The exact PNG in the `png` subfolder was the only result. Picking it opened the document in Photoshop. |
| `Khmer New Year` from another folder | 4,051 ms | Four recent matches outside the library appeared first. Indexed PNGs followed, and the library folder itself was absent. |
| `Khmer New Year` from inside the Khmer New Year folder | 1,135 ms | The same eight rows and the same four outside entries at the top. |
| `Field BG` from inside Khmer New Year | 11,144 ms | Kbach showed an unrelated recent download first and a `Field BG.png` from outside the library. Photoshop's native folder view showed the actual local `Field BG` subfolder. |
| `Asian women video` | 1,711 ms | Zero rows. No indexed filename contained all three query terms. |
| `4974956_Asian_Beautiful_1920x1080.mp4` | 398 ms | Both copies appeared, with the copy outside the asset library ahead of the one under `model/women`. The video was located and left unopened. |

The themed comparison used a temporary 25 ms UI timer to run the probe and deliver the normal search replies. Earlier diagnostic calls sometimes timed out despite the heartbeat advancing, and a known indexed MP4 could leave the bar empty after the worker span completed. The table reports search-worker spans and result order with reliable diagnostic delivery. The two Water Festival queries ran at different cache temperatures, so their durations do not measure a folder-context speedup.

The live index contained 400 files under `Khmer New Year` and 102 under `water festival`. Across both configured locations, 21 filenames under Water Festival and 90 filenames elsewhere included both query words. Several library MP4s matched Asian woman/women through their filename or folder names.

## Causes and improvement targets

- **History can stand in for a missing folder result.** The index stores files. Folder rows in the docked bar can come from history or open Explorer windows. Search folder names too, and pass the current picker folder into the search so matches in it and its subfolders come first. Keep outside matches available after local ones. Verify with an unvisited folder and duplicate filenames in another location. [File index](../../kbach-core/src/index.rs#L353) · [Docked Quick Switch and history](../../kbach-search/src/barctl.rs#L315)
- **Docked name search pays for document-content ranking.** The shared worker runs the full keyword query across configured locations and filters to filename hits afterward. DigUp ranking can fetch content matches per term and run an FTS ranking pass despite those matches being discarded by the bar. Add a filename and folder query path for the docked bar, and measure first and warm queries against this same index. [Shared worker](../../kbach-search/src/main.rs#L253) · [DigUp search](../../kbach-core/src/search.rs#L516)
- **Visible rows can misrepresent the current query.** The launcher leaves prior rows visible when the new query has no matching history until the worker replies. The shared model also puts recent matches first, and the bar takes eight rows from that order. Make the pending state explicit, rank exact names and in-folder matches ahead of weaker recents, and make further matches reachable by scrolling. [Launcher search callback](../../kbach-search/src/main.rs#L369) · [Shared ranking](../../kbach-search/src/lib.rs#L210) · [Docked result cap](../../kbach-search/src/barctl.rs#L413)

## After the fix (folder-first bar)

December 4, 2026, release build of `feat/bar-folder-first-search` with `--debug`, a real native Open dialog (`System.Windows.Forms.OpenFileDialog`, STA, started at the folder) docked by the bar, and the real asset library (`D:\Samnang\[03] Resources\Graphic Design Asset`, 311,067 indexed files). Each query was sent through the new `POST /bar?q=` debug route, which types into the docked bar as a keystroke does and returns the shown rows once the worker reply and the dialog-folder walk have both landed. The index was ready, Listary's desktop process was not running, and `ListaryService.exe` could not be stopped (access denied) and stayed up. Times are from the request to the settled rows, including the HTTP round trip, and are a first search after the dialog opened.

| Query | Dialog folder | Top rows | In-folder before outside | ms |
| --- | --- | --- | :-: | ---: |
| `water festival` | `[01] Project\iCareShop Poster` (outside the library) | Four iCareShop Poster files first, then `water festival stick.png` from the library, then Announcment PSDs. 50 rows. | n/a (nothing of the library is in this folder; its own matches lead) | 440 |
| `water festival` | `...\Graphic Design Asset\water festival` | `png\` x4 (`Water Festival 1-01`, `promo 1`, `promo 2`, `stick`), then folders `poster\cambodia-water-festival`, `khmer-water-festival-poster`, `khmer-water-festival-poster-template` and `cambodia-water-festival.zip`. All 8 inside the folder. 50 rows. | yes | 72 (292 on the first call after launch) |
| `Khmer New Year` | `...\Graphic Design Asset\Khmer New Year` | Folders `Khmer Star New Year Element` and `Happy Khmer New Year` first, then `png\khmer new year (2).png` and five more files inside the folder. 50 rows. | yes | 117 |
| `Field BG` | `...\Khmer New Year` | 1. folder `Khmer New Year\Field BG`, 2. `Downloads\magnific_enhance...jpg`, 3. `D:\telegram desktop backup\Field BG.png`. 3 rows. | yes (the folder is first) | 110 |
| `angkor wat` | `...\Graphic Design Asset` | 1. folder `angkor wat`, then its three files, then `Khmer New Year\KNY Background\Angkor Wat BG - AI (3)/(5).jpg` and two orange-background files from the library. 16 rows. | yes | 128 |

Compared with the baseline above: `Field BG` went from 11,144 ms with an unrelated download first to 110 ms with the real subfolder first, and the `angkor wat` folder, which never appeared before, is now the first row. Lists with more than 8 rows (50 for the water festival and Khmer New Year cases, 16 for `angkor wat`) scroll.

No case failed. Three limits apply. The `water festival` run from outside the library shows a different pattern than the in-folder one on purpose, so it demonstrates only that outside matches still appear. The `Field BG` rows two and three are outside the dialog folder and rank below the folder row. The `angkor wat` rows were sampled once while the walk was warm, and a first call that returns before the folder walk lands would omit the folder row until the walk completes (observed once with an earlier route build that did not wait for the walk, about 65 ms later).
