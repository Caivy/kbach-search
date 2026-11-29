# Phase C launcher verification

Phase C has improved substantially, but the screenshot acceptance criterion is
**not fully met**: the real demo query does not return all three match sources.

## Verified on Linux

- Workspace release tests pass, including the reference model vectors, summon
  detector, selection preservation, aggregate-stage folding and Khmer UTF-8 span
  mapping. Final evidence is in `phase-c/tests-final.txt`.
- Demo evaluation remains **22/25 meaning**, **14/25 keyword**; the gate and corpus
  were not changed. Evidence: `phase-c/eval-final.txt`.
- Windows MSVC release cross-build and portable packaging pass. The package ships
  the model, tokenizer, fonts, licences and ORT/DirectML runtime DLLs.
- Screenshot mode now indexes and searches `../demo/corpus` through the real core
  path, including meaning search, instead of creating illustrative rows. The
  query `ការ` produces filename and Text results at the unchanged 1.5 gate.
- UI uses extension tiles, a fixed shortcut column, source chips, accent spans
  from MatchSource byte ranges, a dotted Meaning underline, light/dark palette
  tokens and a transparent frameless window with a rounded inner surface/shadow.
- Index requests cancel predecessors and wait for the previous index worker to
  finish before starting. The footer folds location stages; embedding counts are
  document counts, using database passage readiness to determine complete files.
- Settings show an editable excluded-folder list. Adding folders refreshes the
  choices immediately. GPU changes invalidate resident searchers on the next
  query. Run-key registration includes `--background`; normal startup shows the
  launcher and background startup leaves it hidden.
- Summon is posted from the hook through `invoke_from_event_loop`; focus-loss and
  tray-menu handling still use timers. Installed MiSans names are detected in the
  two Windows font directories, with bundled Noto Sans Khmer and Inter fallback.
- High-performance DXGI preference is used when available, translated back to
  EnumAdapters1 identity for DirectML; otherwise largest dedicated VRAM wins.
- Renderer startup defaults to winit/femtovg; errors retry in a fresh process with
  winit/software and are logged under `%LOCALAPPDATA%\kbach-search\logs`.

## Screenshots

- `phase-c-launcher.png`: real light results.
- `phase-c-launcher-dark.png`: the same real search in dark colours.
- `phase-c-empty.png`: first-run empty view.
- `phase-c-settings.png`: settings view.

These are Slint software-renderer snapshots. The HTML mockup was rendered with
Chromium and compared visually; the app snapshots were also inspected directly.

## Remaining deviations

- None of 277 tested Khmer filename substrings produced filename, Text **and** Meaning rows together at
  the default gate on this small demo. `បុគ្គលិក` produces Text/Meaning, while
  `ការ` produces filename/Text. The screenshot does not fabricate a Meaning row.
- Geometry and native settings controls are not pixel-identical to the mockup;
  there is no footer progress bar or busy spinner. Dotted underlines span the
  passage area rather than the precise glyph widths. Tile colour bars distinguish
  spreadsheets but other extensions currently share blue.
- Footer counts cover the displayed stage; locations already beyond that stage
  are not included in its denominator. Disconnected configured locations can
  remain Idle in the aggregate until the next configuration change.
- An empty result set still uses first-run wording even with configured locations.
- Installed-font selection and renderer recovery have been compiled, not exercised
  on Windows. Renderer retry currently also retries non-renderer startup errors.

## Windows execution still needed

Follow `docs/windows-run-checklist.md`. Linux cannot verify hook delivery, tray
lifecycle, transparent native corners/shadow, focus, monitor placement, shell
operations, registry persistence, real GPU selection/execution, MiSans font
family resolution, or immediate GPU-switch behaviour on actual hardware.
