# Listary-style redesign

Goal: kbach-search looks and feels like Listary, light theme first. Settings move into a separate Options window. Recently opened files and folders are remembered and rank first when the query loosely matches them. A small launcher bar docks under Open/Save dialogs, and typing in a File Explorer folder opens a search panel in that window.

Reference screenshots (Listary 6): `docs/plan/listary-ref/*.png`.

## Design rules

The brief fixes the look (Listary), so the work is fidelity plus a few deliberate choices. A mockup of these rules: `docs/plan/listary-ref/mockup.png`.

- Type: Latin text in "Segoe UI Variable Text" (falling back to "Segoe UI", then the bundled Inter off Windows). The launcher bar docks beside Explorer and Windows dialogs, so it has to read as the same UI. Khmer stays in the bundled Noto Sans Khmer; an installed MiSans still overrides both. Scale: 22 search, 15 row name, 13 section header and footer, 12 meta, 22/600 Options page title, 14 Options nav and card rows.
- Khmer needs vertical room: a Khmer name is set at 16 px in the same 52 px row, and no text box clips descenders or coeng subscripts (test with `ផែនការលក់ឆ្នាំ ២០២៦.xlsx`).
- Icons: glyphs from the system "Segoe Fluent Icons" font, falling back to "Segoe MDL2 Assets", not drawn paths or emoji. Menu E700, Options E713, search E721, history E81C, favourite E734, tools E90F, General E713, Appearance E790, File search E721, Launcher E7C8, Explorer bar E8B7, About E946. 16 px, `sub` colour, `accent` on the selected nav item.
- Quiet chrome, one loud thing: everything is neutral except the accent on match spans and the selected row. The preview pane is the part that is kbach's own; it keeps its paper-on-rail look.
- Copy, sentence case, plain verbs. Meta origins read as what happened: "Opened 17h ago", "Opened in kbach 2d ago", "Downloaded 20h ago", "On the Desktop, 3d ago", "Picked in the Explorer bar 1h ago". Footer status: "48,210 files ready" / "Indexing 1,204 of 9,880 files", never joined with middle dots. Options labels: "Show recent files before I type", "Where recent files come from", "Files I opened from kbach-search". Bar placeholder "Jump to a folder or file"; its quick-switch row names the real Explorer folder ("Downloads (File Explorer)"), and with no Explorer window open it says "Open a folder in File Explorer to jump to it here".
- Motion: none, except the Actions list replacing the results, which slides in from the right over 120 ms.

## 1. Theme

One Slint `global Theme` holds every colour. Light is the default; the Options window offers Light, Dark, or Follow Windows. Replace the `surface/rule/ink/...` properties on `Launcher` with `Theme.*`.

| Token | Light | Dark |
|---|---|---|
| window | `#ffffff` | `#1f2229` |
| window-border | `#c9d3e0` | `#30353f` |
| divider | `#e3e8ef` | `#30353f` |
| ink | `#1b1f24` | `#e7e9ec` |
| sub | `#69717d` | `#9aa1ac` |
| faint | `#9aa0a6` | `#6a717c` |
| selected | `#dde8fa` | `#24324f` |
| hover | `#eef3fb` | `#2a2f39` |
| chrome (footer, Options sidebar and footer) | `#eef2f8` | `#1b1e24` |
| chrome-selected (Options nav item) | `#cfdff6` | `#2a3550` |
| accent (toggles, OK, tab underline, match highlight) | `#1a6ef5` | `#93a9ff` |
| card-border | `#dde3ea` | `#30353f` |

Keep the existing match-source colours (text, meaning) and preview colours, moved into `Theme`.

## 2. Launcher

Listary's layout: search box, a section header, rows, a footer.

- Search box: 60 px, placeholder "Search files, folders and contents" 22 px faint, a search glyph on the right. Divider below.
- Section header, 30 px, 13 px semibold: "Recent files" when the query is empty, otherwise one header per group: "Recent" (history matches) and "Files".
- Row, 52 px, inset 6 px with 6 px corner radius: 32 px icon (the Explorer icon for the extension, or the folder icon for folders), name 15 px ink with match spans in accent, meta line 12 px sub. Right side: `Ctrl+N` for the first 9 rows, 13 px faint. Selected row `selected`, hovered row `hover`.
- Meta line: `{origin}, {age} ago - {folder}` for history rows (wording in Design rules), `{match source}, {modified date} - {folder}` for search rows. The folder elides in the middle like Listary (`D:\Samn...ject\Catalog`).
- Footer, 44 px, `chrome`: a menu button on the left (Add folder, Reindex, Quit), the index status as small faint text, then "Options ⚙" (opens the Options window) and "Actions →" on the right.
- Actions: Right arrow or the Actions button swaps the list for the selected item's actions (Open, Show in folder, Copy path, Copy name, Remove from recent). Left arrow or Esc goes back.
- Width: the window is 640 px wide while it shows the recent list or no results, and widens to 1100 px with the existing preview pane on the right while a query has results. Keep the top edge fixed and recentre horizontally. Height stays 520 px.
- Shortcuts stay: Up/Down, Enter, Ctrl+Enter (show in folder), Ctrl+C, Ctrl+O, Ctrl+1..9 (was 1..5), Esc.

## 3. Recent files and folders

New module `kbach-search/src/history.rs`, platform independent and unit tested.

```rust
pub enum Kind { File, Folder }
pub enum Origin { Kbach, WindowsRecent, Downloads, Desktop, ExplorerBar }
pub struct Visit { pub path: PathBuf, pub kind: Kind, pub origin: Origin, pub last: i64, pub count: u32 }
pub struct History { visits: Vec<Visit> }   // %APPDATA%\kbach-search\history.json, newest 500
```

- `record(path, kind, origin, now)`: upsert by path, `count += 1`, `last = now`.
- `frecency(visit, now) = (1 + ln count) * 0.5^(age_hours / 72)`.
- `recent(sources, limit)`: newest first, filtered by enabled origins and by the file still existing.
- `fuzzy(query, name) -> Option<(score, spans)>`: case-insensitive subsequence over the file name; bonuses for a prefix, word starts (after space, `_`, `-`, `.`, case change) and consecutive runs; score normalised to 0..1. A visit counts as a match at score >= 0.5, which is the "kinda matches" bar. Tests pin examples on both sides of it, including Khmer names.
- Live sources, read on summon on a background thread and merged with the stored visits: `%APPDATA%\Microsoft\Windows\Recent\*.lnk` resolved with `IShellLinkW` (only links newer than the last read), and the newest top-level entries of the Downloads and Desktop known folders. Only kbach's own opens and Explorer bar picks are written to `history.json`.
- Ranking: `Row` gains `recent: Option<f32>` (fuzzy score times frecency). `LauncherModel` takes a new `Message::Recent { query, rows }` produced on the UI thread on each keystroke. `apply` merges by path (a search hit for the same file keeps its spans and source and takes the recent score), then sorts rows with a recent score first, by that score, then the existing `HitRank` order.
- Recording: Open, Ctrl+N, and Show in folder record the file (and the folder for Show in folder) with origin `Kbach`. Opening a folder row opens Explorer on it.

## 4. Options window

A second Slint window `Options`, 1080x630, native frame, title "Options". Layout per `listary-ref/options.png`: a 220 px `chrome` sidebar with icon + label nav items, a white content area with a 22 px page title and Listary-style cards (1 px `card-border`, 6 px radius, rows with a label and a toggle on the right), and a 60 px `chrome` footer with OK (accent), Cancel, Apply.

Pages:

- General: Start with Windows; Use the GPU for meaning search (shows the device label); Reindex now, with the index status.
- Appearance: Theme (Light, Dark, Follow Windows).
- File Search: search locations (drives and folders, each a toggle; folders also get Remove), Add folder; excluded folders with Add, edit and Remove.
- Launcher: Suggest before searching; suggestion sources: kbach history, Windows recent files, Downloads, Desktop; Clear history.
- Explorer bar: Show under File Explorer; Show under Open and Save dialogs.
- About: version.

The window edits a draft `Settings` value. Apply and OK save it (config, autostart, theme, and a reindex only when locations or excluded folders changed); Cancel and closing drop it. The old inline settings panel and its `settings` flag are deleted. The tray's Settings item and the footer's Options button open this window. First run opens it on File Search.

Config gains (serde defaults, so old files still load): `theme` (default Light), `suggest_recent` (true), `recent_sources` (all true), `explorer_bar` (true), `dialog_bar` (true).

## 5. Explorer bar

One Slint window, `Bar` (no frame), in two modes. Under Open/Save dialogs it is a 480 px search bar. In File Explorer it is a type-to-search panel that typing opens. The bar no longer docks under File Explorer windows.

### Open/Save dialogs

A 480 px window: a 36 px row with a search box and two buttons (history clock, Options wrench), and a results list that appears when the box has focus (up to 8 rows, 32 px each).

- Native side (`explorer.rs`): out-of-context `SetWinEventHook` for `EVENT_SYSTEM_FOREGROUND`, `EVENT_OBJECT_LOCATIONCHANGE`, `EVENT_OBJECT_DESTROY` and `EVENT_OBJECT_HIDE`, on the summon hook thread, which already pumps messages. Targets: Open/Save dialogs (`#32770` with a file name edit, control id 1148, inside `ComboBoxEx32`), behind `dialog_bar`.
- Placement: owned by the dialog (`GWLP_HWNDPARENT`), so it follows its z-order and hides when it minimises. Centred under the dialog's bottom edge, or inside that edge when the work area has no room. The list opens below the row, or above it when there is no room below; the row stays put. The bar hides when the foreground becomes anything other than the dialog or the bar, and when the dialog closes. A bar that hides while in front hands activation on, so it never stays the hidden foreground window.
- Empty box with focus: "Quick switch" rows for the folders open in Explorer windows (`IShellWindows`), the first labelled `Ctrl+G`. A click on the history or tools button that also focuses the bar does that button's action, not the quick list.
- Typing: history matches (files and folders) plus file name search results (keyword only, no meaning search). The search worker takes `SearchRequest { surface: Launcher | Bar, query, meaning }` and replies to that surface's own `LauncherModel`.
- History button: a "Folder" section then a "File" section from the history (`listary-ref/history-menu.png`).
- Picking a row writes the path into the file name edit and presses OK, which navigates into a folder or picks a file. Recorded with origin `ExplorerBar`. Esc returns focus to the dialog.

### Type to search in File Explorer

Typing a letter while browsing a folder in File Explorer opens a 440 px panel inside that window's bottom-right corner: the search box at the bottom holding the typed text, the kbach mark at its right, and results above it, best match nearest the top, `Ctrl+1..9` on the right, matched letters in the accent.

- Trigger, in the low-level keyboard hook (`windows.rs`, asking `explorer::take_key`): a key down with no Ctrl, Alt or Win held, while the foreground window is `CabinetWClass` and `GetGUIThreadInfo` on its thread reports the focus in the file list (the `DirectUIHWND` under `SHELLDLL_DefView`). Never from the address bar, the search box, a rename `Edit`, the navigation pane or a menu. The key is translated with `ToUnicodeEx` in the Explorer thread's layout (`GetKeyboardLayout`), so a Khmer layout types Khmer, and must give visible characters (not Space, the Khmer zero-width space, Enter, Tab, Backspace or Esc). The hook swallows the key, so Explorer's own type-to-select does not also fire, and posts the text to the UI thread. Until the panel holds the keyboard, the hook keeps taking that window's typing, whether it lands in Explorer or already in the bar: any text (spaces too), Backspace, Enter, Esc, Up and Down, posted in order, so a burst typed as the panel opens reaches the box as typed. It stops when the panel is in front or closes, 2 s after the last key it took, or when the user moves Explorer's keyboard to another of its controls. An Enter typed before the folder walk lands picks once it does. Behind `explorer_type_search` (default true), which replaces `explorer_bar`; old config files load through a serde alias.
- Panel: the `Bar` window with `panel` set, using the list-above layout. Placed 16 px inside the right and bottom edges of the Explorer window's visible frame (`DWMWA_EXTENDED_FRAME_BOUNDS`), cut to the work area, and growing upward as results arrive. Owned by the Explorer window. It takes the keyboard with the typed text in the box and the caret after it; keys typed before it is in front join the box. Esc, losing the keyboard, or the Explorer window moving, minimising or closing hides it. A foreground report that arrives after the bar took the foreground is stale and ignored. A File Explorer window that takes the keyboard back within 1 s of the panel opening, as one that is itself just opening does, loses it to the panel again, once. When it had the keyboard, it gives it back to Explorer first.
- Results, deduplicated by path, 9 rows in view and the rest scrolling, at most 50:
  1. Entries of the Explorer window's folder (`IShellWindows`, the active tab's `LocationURL`), fuzzy-matched with `history::fuzzy`, no path shown. A location with no file path, such as This PC, has none.
  2. Entries of its subfolders, breadth-first to depth 3, at most 5,000 entries and 150 ms, walked on a background thread and cached per folder for 30 s. The path shown is relative to the folder.
  3. History matches, then file name hits from the index, with middle-elided absolute folders.
  Groups 1 and 2 are ranked together by fuzzy score, the folder's own entries 0.05 ahead, so a prefix match in a subfolder (`model.onnx` for "mod") beats letters scattered through a name in the folder. The folder's own entries list every subsequence match ("models" for "d"); a subfolder's must clear the history's 0.5 match bar.
- Actions: Enter navigates the Explorer window's active tab to a folder (`IWebBrowser2::Navigate2`, every optional argument an empty `VARIANT` since the call crosses into Explorer's process; `IShellBrowser::BrowseObject` on the same tab if that fails) or opens a file. Ctrl+Enter selects a file in that window (`IShellFolderViewDual::SelectItem`), first navigating to its folder if the window shows another. Ctrl+1..9 picks a row. Picks are recorded with origin `ExplorerBar`. Every pick, in the panel and the dialog bar, is logged with what asked for it (`bar: pick row N by enter|ctrl+enter|click|ctrl+N|ctrl+g`) and must trace back to the user: the keyboard hook saw that key pressed while the bar was in front, within 3 s and not used by another pick, or the cursor is over the bar for a click. Otherwise it is refused and logged (`bar: refused a pick ...`).

Options > Explorer bar: "Type to search in File Explorer" (`explorer_type_search`) and "Show the bar under Open and Save dialogs" (`dialog_bar`).

## Delivery

One commit per section, in the order 1 to 5, each building for `x86_64-pc-windows-msvc`, passing `cargo test -p kbach-search`, and with an updated `--demo-screenshot` capture where it changes pixels.
