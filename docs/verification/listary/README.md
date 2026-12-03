# Listary-style redesign: verification

Evidence for the commits on `feat/listary-redesign`: the five spec sections, then the type-to-search panel that replaced the bar docked under File Explorer, and the fixes from its first Windows run. The spec is [docs/plan/listary-style-redesign.md](../../plan/listary-style-redesign.md); the reference screenshots are in `docs/plan/listary-ref/`.

All screenshots were captured on Linux with the demo corpus (`demo/corpus`) and a made-up demo history. Segoe Fluent Icons and Segoe MDL2 Assets do not exist on this host, so glyphs (search, footer buttons, Options nav icons) show as placeholder shapes. Windows renders the real glyphs.

## Commit 1: `2e65847` one Theme global for every colour, light by default

Moves the Slint markup into `kbach-search/ui/{theme,widgets,launcher}.slint`, imported by the `slint!` macro. Every colour comes from a `Theme` global instead of the launcher's own `surface/rule/ink` properties. `Config.theme` (light, dark, system) is added; config files written before it load as light. Fonts resolve to Segoe UI Variable Text, Segoe UI or Inter, with Segoe Fluent Icons or MDL2 Assets for glyphs. Match highlights use the new accent.

These two captures still show the layout from before commit 2 (footer reads "Settings", preview header has a Copy path button).

![Light theme, query ការ with three results and the preview pane](1-theme-light.png)
`1-theme-light.png`: light theme (the default). Three results with the match spans in the accent blue, the selected row tinted, a chrome-coloured footer.

![Dark theme, same query](1-theme-dark.png)
`1-theme-dark.png`: the same screen with the dark tokens applied (`KBACH_DARK`).

## Commit 2: `0ff3155` Listary layout with grouped rows, footer and an Actions list

Search box with placeholder and search glyph, 30 px group headers, 52 px inset rows with a 32 px icon, 15 px name (16 px for Khmer), a meta line (what found the file, when it changed, middle-elided folder) and `Ctrl+1..9`. The footer holds a menu (Add folder, Reindex, Quit), the index status, Options and Actions. Right arrow at the end of the query, or the Actions button, slides in the selected row's actions over 120 ms; Left or Esc goes back. The window is 640 px wide for the recent list or no results and 1100 px with the preview, keeping its top edge and recentring horizontally.

![Launcher with a query and results](2-launcher-results.png)
`2-launcher-results.png`: query ការ. A "Files" group header, three rows with meta lines such as "File name, 28 Nov 2026 - /home/na.../demo/corpus", `Ctrl+1..3` on the right, the preview pane at 1100 px, and the footer with Options and Actions.

![Launcher with an empty query and no recent files](2-launcher-empty.png)
`2-launcher-empty.png`: empty query, empty history (`KBACH_EMPTY`). 640 px wide, "Recent files" header and the line "Files you open from kbach-search show up here."

![Actions list for the selected file](2-launcher-actions.png)
`2-launcher-actions.png`: the Actions list (`KBACH_ACTIONS`) for the first result: Open (Enter), Show in folder (Ctrl+Enter), Copy path (Ctrl+C), Copy name. "Remove from recent" does not exist yet; commit 3 adds it.

## Commit 3: `60cee36` remember recent files and folders and rank them first

New `history` module: visits upserted by path with a count and last time, frecency `(1 + ln count) * 0.5^(age_hours / 72)`, and a case-insensitive fuzzy subsequence score (0.5 is the match bar). kbach's opens and Show in folder are saved to `history.json` (newest 500). Windows Recent shortcuts, Downloads and Desktop are read on summon on a background thread and merged live. `LauncherModel` takes `Message::Recent` on each keystroke, so a search hit for a recent path takes the recent score and recent rows sort first. Folders get Explorer's folder icon and open in Explorer. Config gains `suggest_recent` and `recent_sources`.

![Empty query listing recent files, newest first](3-recent-files.png)
`3-recent-files.png`: empty query with the demo history. "Recent files" header, rows with meta lines "Opened 17h ago", "Opened in kbach 19h ago", "Downloaded 20h ago", a folder row (`corpus`) with the folder icon, and `Ctrl+1..7`.

![Query with a Recent group above a Files group](3-recent-first.png)
`3-recent-first.png`: query ការ. Two history matches under "Recent" ("Downloaded 20h ago", "On the Desktop, 3d ago") rank above the plain search hit under "Files".

## Commit 4: `09a8ea9` separate Options window editing a draft of the settings

A second Slint window, Options (1080x630, native frame): a 220 px chrome sidebar with glyph and label nav items, Listary-style cards with switches, and an OK, Cancel, Apply footer. Pages: General, Appearance, File search, Launcher, Explorer bar, About. The window edits a draft `Settings` value; Apply and OK save config, autostart and theme, and reindex only when locations or excluded folders changed; Cancel and closing drop it. The launcher's inline settings panel is removed; the footer's Options button and the tray's Settings item open the window, and first run opens it on File search. Config gains `explorer_bar` and `dialog_bar`.

![Options, General page](4-options-general.png)
`4-options-general.png` (`KBACH_OPTIONS=0`): Start with Windows (off), Use the GPU for meaning search (on), Reindex now with the index status "Not indexed yet".

![Options, Appearance page](4-options-appearance.png)
`4-options-appearance.png` (`KBACH_OPTIONS=1`): Theme radio group with Light selected, Dark, Follow Windows.

![Options, File search page](4-options-file-search.png)
`4-options-file-search.png` (`KBACH_OPTIONS=2`): search locations with a toggle, Add folder, and the list of excluded folders each with Remove.

![Options, Launcher page](4-options-launcher.png)
`4-options-launcher.png` (`KBACH_OPTIONS=3`): "Show recent files before I type", the four "Where recent files come from" switches, and Clear history.

![Options, Explorer bar page](4-options-explorer-bar.png)
`4-options-explorer-bar.png` (`KBACH_OPTIONS=4`): "Show under File Explorer" and "Show under Open and Save dialogs", with a one-line description of the bar. The About page has no screenshot.

## Commit 5: Explorer bar

A third Slint window, `Bar` (480 px, no frame), docks under File Explorer windows and Open/Save dialogs, each behind its Options toggle. `explorer.rs` runs out-of-context WinEvent hooks (foreground, location change) on the summon hook thread, classifies the target (`CabinetWClass`, or `#32770` with a file name box), and places the bar owned by the target, centred under its bottom edge or inside it. Empty box: Quick switch rows for the other folders open in Explorer (`IShellWindows`), the first on Ctrl+G. Typing: history matches at once, then keyword-only file name results from the shared search worker, which now takes `SearchRequest { surface, query, meaning }` and replies to that surface's own model. Picking navigates Explorer through `IWebBrowser2::Navigate2`, or writes the path into a dialog's file name box and presses OK, and records the pick as "Picked in the Explorer bar". Esc hands focus back to the target.

![Bar with an empty box: one Quick switch row](5-bar-quick.png)
`5-bar-quick.png` (`KBACH_BAR=quick`): the placeholder "Jump to a folder or file", the history and Options buttons, and one Quick switch row "corpus (File Explorer)" with Ctrl+G. Off Windows the demo corpus stands in for the open Explorer folder.

![Bar history list](5-bar-history.png)
`5-bar-history.png` (`KBACH_BAR=history`): the history button's list, a "Folder" section then a "File" section, each row with its parent folder on the right.

![Bar history list, dark](5-bar-history-dark.png)
`5-bar-history-dark.png`: the same with `KBACH_DARK`.

![Bar history list opened above the search row](5-bar-history-above.png)
`5-bar-history-above.png` (`KBACH_BAR=history KBACH_BAR_ABOVE=1`): the same list opened above the search row, as it does when the docked window reaches the bottom of the work area. The search row keeps its docked position; only the list changes side.

![Bar results for a query](5-bar-search.png)
`5-bar-search.png` (`KBACH_BAR=ការ`): two history matches under "Recent" above a file name hit under "Files", with the match spans in the accent colour.

## Type to search in File Explorer: `691cc9f`

The bar no longer docks under File Explorer windows. Typing a letter in an Explorer folder's file list opens a 440 px panel inside that window's bottom-right corner: the `Bar` window with `panel` set, its list above the box. The keyboard hook (`explorer::take_key`) checks for File Explorer in front with the keyboard in its file list (`GetGUIThreadInfo`: the `DirectUIHWND` under `SHELLDLL_DefView`) and no Ctrl, Alt or Win held. It translates the key with the Explorer thread's layout and swallows it. The panel lists the folder's own entries, then its subfolders' (breadth-first to depth 3, at most 5,000 entries and 150 ms, on a background thread, cached per folder), then history matches and file name hits, one row per path. Enter navigates or opens, Ctrl+Enter selects the file in that Explorer window, Ctrl+1..9 picks a row. `explorer_type_search` replaces `explorer_bar`, which still loads.

Two fixes to the dialog bar landed just before it: `66ea126` hands activation on when the bar hides while in front, so double Ctrl keeps working, and `494968c` lets a click on the history or tools button do its action on the first click.

![Type-to-search panel for "d"](6-type-search.png)
`6-type-search.png` (`KBACH_BAR=type`, recaptured at `b630dae`): "d" typed in File Explorer on a demo copy of kbach-search's install folder. The box is at the bottom with the kbach mark on its right. Above it, best match first: the folder's own DirectML.dll, onnxruntime.dll, onnxruntime_providers_shared.dll, pdfium.dll, models, PDFium-LICENSE.txt and README.txt with no path, then WKing D20.png from the history and employee-handbook.docx from the index, each with its middle-elided absolute folder. model.onnx, whose only "d" sits mid-name in a subfolder, is under the match bar since `1b7d2a2`. Ctrl+1..9 on the right, matched letters in the accent. The capture is 550x419 physical px at scale 1.25: 440 px wide.

![Type-to-search panel for "mod"](6-type-search-mod.png)
`6-type-search-mod.png` (`KBACH_BAR=type KBACH_DEMO_QUERY=mod`): the folder's models, then model.onnx from `models/granite-r1-107m` (`models\granite-r1-107m` on Windows), a prefix match one folder down, above the folder's own onnxruntime_providers_shared.dll, whose m, o and d are scattered. Index hits follow.

![Options, Explorer bar page](6-options-explorer-bar.png)
`6-options-explorer-bar.png` (`KBACH_OPTIONS=4`): "Type to search in File Explorer" and "Show the bar under Open and Save dialogs".

The dialog bar's captures (`KBACH_BAR=history KBACH_BAR_ABOVE=1`, `KBACH_BAR=ការ`) render the same as at `494968c`. `5-bar-search.png` predates `d5d18ce`, so it still shows a content match under "Files" that the bar now leaves out.

## Type-to-search fixes from the first Windows run

A Windows 11 run of `582c9ad` (Explorer maximized) found three faults; each commit fixes one. No Windows run of the fixes was possible from this host, so the log lines they add are how the next run confirms them.

- `8e37c0b` Enter on a folder row did not navigate (`bar: pick did not go through, not recorded`). `IWebBrowser2::Navigate2` got null pointers for its optional arguments; the call crosses into Explorer's process, whose marshaler reads them, which fails with RPC_X_NULL_REF_POINTER. They now point at empty VARIANTs, with `IShellBrowser::BrowseObject` on the same tab as a fallback. Failures log `bar: navigate: <step> failed: <message> (<HRESULT>)`.
- `1b7d2a2` For "mod", onnxruntime_providers_shared.dll ranked above model.onnx. The folder's and its subfolders' entries are ranked together; subfolder entries need a 0.5 score. Unit test `a_prefix_match_in_a_subfolder_beats_a_scattered_match_in_the_folder`.
- `b630dae` Picks fired without Enter, a click or Ctrl+N, only when keys were typed while the keyboard passed from Explorer to the panel. Reading the code did not show which pick path fired, so every pick now logs `bar: pick row N by <trigger>: <path>` and must be backed by the hook seeing that key pressed in the bar, or the cursor over the bar for a click; others log `bar: refused a pick of row N by <trigger>: <what was missing>`. Until the panel holds the keyboard, the hook keeps taking the window's typing (text, Backspace, Enter, Esc, Up, Down) and posts it in order. A stale foreground report no longer closes the panel (`bar: ignored a late foreground report ...`), and a just-opened Explorer window that takes the keyboard back within 1 s loses it again once (`bar: File Explorer took the keyboard back as the panel opened, taking it again`).

## Keyboard picks from the second Windows run

A run of `d747d0f` confirmed ordered fast typing, the "mod" ranking and click navigation, with no unexplained pick during fast typing. It also showed the `b630dae` guard refusing every deliberate keyboard pick: the operator's Enter (`refused a pick of row 1 by enter`) and Ctrl+1. The handoff changes had already stopped the stray picks, and the guard only blocked real ones.

- The guard and its press bookkeeping are gone. Enter, Ctrl+Enter, Ctrl+1..9, Ctrl+G and clicks pick on the bar's own Slint events, and every pick still logs `bar: pick row N by <trigger>: <path>`. Slint 1.19.1 drops winit's synthetic focus-gain key presses other than modifiers (`winitwindowadapter.rs`), so a focus change alone cannot pick.
- During the handoff the hook takes Enter and Ctrl+Enter only while the Explorer window itself is in front, so Explorer never also opens its selection. Such an Enter picks only when the panel already lists rows for the whole query and its folder walk has landed; otherwise it is dropped (`bar: Enter typed before the panel listed its rows, dropped`), never kept for later rows. With the panel in front, Enter is the panel's own.
- Only a row of the open list can be picked, so a second Enter after a pick finds nothing (the dialog bar used to reopen the last row). A held pick key's auto-repeat does nothing: unit test `pick_keys_act_once_and_their_auto_repeat_does_nothing`, which failed with each key acting twice before the change.
- Whether the keyboard hook sees keys typed into kbach-search's own windows is still open. The log now says `keyboard hook: saw a key while a kbach-search window was in front` once per run, and `summon: Ctrl tap ... while kbach-search is in front`. If neither appears after typing in the panel, the hook is not called for this process's windows; if the tap appears but double Ctrl does nothing there, the fault is after the detector. The double Ctrl cut-short line no longer names the key.
- Typing in File Explorer sometimes opened no panel, or a panel with only the first letter. A screenshot run of the probe build showed the hook taking the key (Explorer never got it), yet the bar's handler never ran, 10 s later and with the app responding: 3 of 6 runs, by click-away and by Esc alike. Each key reached the UI thread only through its own `invoke_from_event_loop` wake-up. The hook now queues the keys it takes (`explorer::take_typed`); each wake-up takes the whole queue in order, and a 50 ms timer on the UI thread takes it too. 10 of 10 click-away runs then opened the panel with "mod". No run logged `bar: N key(s) typed in File Explorer arrived without their wake-up`, so the timer never delivered a key itself; the likely effect is that its regular wake-ups let the event loop run the deferred events (inferred, not shown). When the hook leaves a key to Explorer it logs why (`type-to-search: left a key to File Explorer: <reason>`), never the key.

## Spec deviations

Commits 1 to 4:

- No `build.rs`/`slint-build`. The separate `.slint` files are imported by the `slint!` macro (`export { X } from "../ui/x.slint"`), which tracks the imported files. This avoids building `i-slint-compiler` a second time.
- `Config` fields landed in the commit that uses them: `theme` in commit 1, `suggest_recent` and `recent_sources` in commit 3, `explorer_bar` and `dialog_bar` in commit 4. `RecentSources` is `{ kbach, windows_recent, downloads, desktop }`; the `kbach` toggle covers both the `Kbach` and `ExplorerBar` origins.
- `History` has two fields beyond `visits`: `hidden: Vec<(PathBuf, i64)>` (Remove from recent hides live entries up to that time) and `cleared: i64`, plus a non-serialised `live` list for Windows Recent, Downloads and Desktop. Extra API: `suggest()`, `merge_live()`, `remove()`, `clear()`, `find()`, `visits()`.
- `LauncherModel` keeps `hits` and `recent` separately and rebuilds `rows`; history-only rows have `source == "Recent"`. Row ids are display paths without the `\\?\` prefix, so a hit and a visit of the same file merge.
- The Actions list opens on Right arrow only when the caret is at the end of the query, so Right still moves the caret while editing. "Remove from recent" shows only for recent rows.
- The preview header lost its Copy path button (it is in Actions and on Ctrl+C) to fit the 1100 px layout.
- The footer status shows "{n} files ready" from the scan count; the GPU device label moved to Options > General.

Commit 5:

- The history button's "Folder"/"File" list shows in the bar's own list, not a popup: a `PopupWindow` would be clipped to the 38 px window. It holds up to 4 folders and fills to 8 rows with files.
- Quick switch rows have no group header and no folder detail, as in Listary (`dialog-bar.png`).
- The search worker serves a bar keyword search while a launcher meaning search waits out its 350 ms debounce; the bar's request goes first when both are pending.
- On Windows the bar is shown once at startup and hidden natively, so Slint keeps it alive; from then on `ShowWindow`/`SetWindowPos` show and hide it.
- No Windows run of the bar was possible from this Linux host: hooks, placement, `IShellWindows`, `Navigate2` and the dialog pick are build-checked against windows 0.61.3 only. The Linux captures cover the bar's markup and list logic.

Type to search:

- The panel's local rows are ranked by fuzzy score, as the spec asks, so for "d" the `.dll` matches come before `models`, `PDFium-LICENSE.txt` and `README.txt`. The reference screenshot lists the same rows alphabetically.
- Every subsequence match of the folder itself is listed, as in the reference ("models" for "d"). Since `1b7d2a2` its subfolders' entries must clear the history's 0.5 match bar and are ranked together with the folder's own (0.05 behind on equal scores), so the reference's model.onnx for "d" no longer shows. The history and index rows keep their own bars.
- There is no kbach logo asset, so the kbach mark is a 20 px accent square with a white "k", the colour of the tray icon.
- The panel hands the keyboard back to Explorer only when it had it. When the user switches to another app, the panel hides without pulling focus back to Explorer.
- Ctrl+1..9 always label the first nine rows; scrolling does not renumber them.
- Explorer's tabs share one window. The panel, navigation and selection use the active tab: the first `ShellTabWindowClass` child, matched to its browser through `IShellBrowser::GetWindow`.
- The first Windows run, of `582c9ad`, found the panel opening, placed and filled as specified, and the three faults the next section fixes. Those fixes are build-checked only.

## Reproduce the screenshots

Build the debug binary, then run from `kbach-search/`:

```sh
cd kbach-search
KBACH_SCREENSHOT=../docs/verification/listary/2-launcher-results.png \
  ../target/debug/kbach-search --demo-screenshot
```

`--demo-screenshot` uses a made-up history over `demo/corpus` and never writes the real `history.json`. The default query is ការ (override with `KBACH_DEMO_QUERY`, and the corpus folder with `KBACH_DEMO_FOLDER`). Environment variables:

| Variable | Effect |
|---|---|
| `KBACH_SCREENSHOT=<png>` | Where to write the capture. |
| `KBACH_EMPTY` | Empty query and empty history (the 640 px layout). |
| `KBACH_DARK` | Apply the dark theme. |
| `KBACH_ACTIONS` | Open the Actions list for the selected row. |
| `KBACH_OPTIONS=<page>` | Capture the Options window on that page: 0 General, 1 Appearance, 2 File search, 3 Launcher, 4 Explorer bar, 5 About. |
| `KBACH_BAR=quick\|history\|<query>` | Capture the dialog bar: quick-switch list, history list, or the results for `<query>`. |
| `KBACH_BAR=type` | Capture the type-to-search panel: `KBACH_DEMO_QUERY` (default `d`) typed in a demo folder made under the temp folder. |
| `KBACH_BAR_ABOVE` | With `KBACH_BAR`, open the bar's list above its search row. |

Set `SLINT_BACKEND=winit-software` for the Options and bar captures. With the default femtovg renderer, `take_snapshot` fails for those windows on this host.

## Test and build output

At `b630dae`. `cargo test -p kbach-search`:

```
    Finished `test` profile [unoptimized] target(s) in 0.53s
     Running unittests src/lib.rs (target/debug/build/kbach-search/e2ce21d575bffb55/out/kbach_search-e2ce21d575bffb55)
test result: ok. 57 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.60s
     Running unittests src/main.rs (target/debug/build/kbach-search/120509f2c351dfa7/out/kbach_search-120509f2c351dfa7)
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

`cargo test -p kbach-core` (at `691cc9f`; `kbach-core` has not changed since):

```
     Running unittests src/lib.rs (target/debug/build/kbach-core/c06f6504ccff4fc3/out/kbach_core-c06f6504ccff4fc3)
test result: ok. 16 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.06s
     Running tests/locations.rs (target/debug/build/kbach-core/c6c86ca144075432/out/locations-c6c86ca144075432)
test result: ok. 17 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.17s
     Running tests/ref_vectors.rs (target/debug/build/kbach-core/a38a11ad468d2798/out/ref_vectors-a38a11ad468d2798)
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 6.58s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

`cargo xwin build --locked --release -p kbach-search --target x86_64-pc-windows-msvc` at `b630dae` (the one warning is the `slint!` edition notice, also on `main`):

```
warning: `kbach-search` (bin "kbach-search") generated 1 warning
    Finished `release` profile [optimized] target(s) in 30.22s
```
