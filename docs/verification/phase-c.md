# Phase C launcher preview

Phase C is **incomplete**. This commit provides a compiling Windows/Linux Slint
preview and a portable archive, not a completed launcher release.

## Verified on Linux

- Baseline and new workspace release tests pass, including the restored real
  Granite R1 model's reference vectors, launcher selection/stale-result behavior,
  Ctrl shortcuts and synthetic summon timing/held-key/intervening-key cases.
- Windows MSVC release cross-build succeeds with DirectML enabled. ORT is loaded
  dynamically; packaging obtains the official Microsoft.ML.OnnxRuntime.DirectML
  1.24.4 x64 runtime and includes the cached DirectML DLL.
- Fresh demo SQLite index: keyword **14/25**, meaning **22/25**. Existing default
  demo cache had R2 fingerprints, so evaluation used `/tmp/kbach-phase-c-eval.sqlite`.
- `phase-c-launcher.png` is a real Slint software-renderer snapshot with Khmer,
  Text and Meaning rows, using `--demo-screenshot`; it uses illustrative rows,
  not an interactive search over the demo files.
- Pure launcher model preserves selected path identity across merged rows and
  rejects stale queries; per-worker searchers and their embedders remain resident.

## Windows execution still needed

Follow [the checklist](../windows-run-checklist.md). Linux cross-compilation does
not verify hook delivery, tray lifecycle, focus/window placement, shell actions,
GPU execution and adapter labeling, app theme, autostart, fonts or performance
on the user's machine. Logs append to
`%LOCALAPPDATA%\kbach-search\logs\launcher.log`.

## Known gaps and deviations

- Visual fidelity is partial: query/result/footer geometry and palette follow the
  mockup, but matched spans, label chips, dotted Meaning underline, file extension
  tiles, rounded native corners and shadow are not complete.
- Bundled Inter and Noto Sans Khmer OFL fonts render Khmer. Installed MiSans lookup
  has not been implemented. Renderer fallback requires explicit
  `SLINT_BACKEND=winit-software`; automatic retry is not implemented.
- Settings offer drive/folder checkboxes and exclusions, GPU and autostart controls.
  Drive labels/sizes are incomplete, exclusions use a single-line input, and added
  folders do not immediately refresh the checklist. Fixed drives are preselected
  on first run without starting indexing until requested.
- GPU preference uses greatest dedicated VRAM with the matching EnumAdapters1
  index/name; EnumAdapterByGpuPreference preference ordering is not implemented.
- Index progress is per-location, not aggregated. Meaning counts describe passages
  rather than documents. Refresh currently follows progress events on the query
  path; concurrent reindex requests are not serialized/cancelled.
- Keyboard navigation updates model selection, but keyboard routing through the
  query widget and selected-row scrolling require Windows validation.
- The final preview remains visible on initial startup. The tray can summon it;
  background-only autostart behavior is not separated from ordinary startup.
- Win32 callback posts to a channel polled by the UI timer rather than a native
  window message. GPU setting takes effect on the next worker reload/reindex.

## Build environment notes

The installed cargo-xwin SDK needed `DirectML.lib` and `PathCch.lib` aliases to
its lowercase libraries on the case-sensitive Linux filesystem. ORT's initial
static archive copy step needed release/build/{examples,deps} directories.
The package script creates the latter. Build in release mode to conserve disk.

## Artifacts

- Implementation commit: `a1f3d07`.
- Archive: `dist/kbach-search-windows-x64.zip`, **227,917,903 bytes**
  (217.36 MiB), including exe, three runtime DLLs, model/tokenizer and font licences.
- Screenshot: `docs/verification/phase-c-launcher.png` (640 × 420).
- Evidence: [release tests](phase-c/tests.txt), [model tests](phase-c/model-tests.txt),
  [Windows build](phase-c/windows-build.txt), [Linux check](phase-c/linux-check.txt),
  [demo eval](phase-c/eval.txt).
