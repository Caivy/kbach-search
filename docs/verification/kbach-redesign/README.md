# Kbach redesign: verification

These are screenshots of the real app, taken with `--demo-screenshot` and the `KBACH_WELCOME`, `KBACH_DEMO_QUERY`, `KBACH_EMPTY`, `KBACH_BAR` and `KBACH_DARK` variables, using a scratch APPDATA and the demo corpus. `side-by-side/` puts each one next to the matching step of the throwaway HTML prototype.

| Screen | Real app | Side by side |
| --- | --- | --- |
| Welcome | welcome.png | side-by-side/welcome.png |
| Pick folders | folders.png | side-by-side/folders.png |
| Indexing | indexing.png | side-by-side/indexing.png |
| Launcher, empty | launcher-empty.png | side-by-side/launcher-empty.png |
| Launcher, results (wide, with preview) | launcher-results.png, launcher-wide.png | side-by-side/launcher-results.png |
| Launcher, no results | launcher-noresults.png | side-by-side/launcher-noresults.png |
| Bar, dialog mode | bar-dialog.png | side-by-side/bar-dialog.png |
| Bar, panel mode | bar-panel.png | side-by-side/bar-panel.png |
| Dark launcher, Options | launcher-dark.png, options.png | |
| Font and pattern in both renderers | font-and-pattern-femtovg.png, font-and-pattern-software.png | |

## Differences kept on purpose

- **No file counts on the folder tiles.** Each tile shows its path, or a drive's label and size. A count would need a scan before indexing starts.
- **No suggestion chips on the empty launcher.** The prototype's chips are demo data and the app keeps no query history. The recent files take their place.
- **Real Windows file icons** instead of the coloured extension tiles.
- **Unselected matches are dark gold text.** The prototype puts a highlight behind them, and Slint styled text cannot draw a background. Selected rows keep the honey underline.
- **The 1100 px preview pane stays.** It is restyled to the new tokens.
- **The no-results screen has a "Turn on meaning search" button and no link under the card.** The button uses the same switch as Options. Nothing exists outside the window to hold a link.
- **The menu and Options open from a ☰ at the right of the key guide.**
- **After a sign-in start (`--background`) the welcome window waits for the first Ctrl Ctrl or the tray, instead of opening by itself.**
- **"Takes about a minute" sits inside the green panel.** Nothing exists outside the window to hold it.
- **Paragraph lines are tighter.** Slint has no line-height setting.
- **The bar's band is 36 px, not 42 px.** The bar's geometry in Rust is unchanged.
- **The bar shots show no honey focus ring.** The demo window does not have keyboard focus.
- **The launcher keeps its fixed height**, so the no-results screen has empty space under it.
