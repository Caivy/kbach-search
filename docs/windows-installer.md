# Windows installer

`kbach-search-windows-x64-setup.exe` is an offline, per-user NSIS installer for Windows x64. The portable ZIP stays supported. Both are built from one payload, the staged folder `dist/kbach-search-windows-x64/` that `scripts/package-windows.sh` writes (executable, ONNX Runtime and DirectML DLLs, PDFium and its license, fonts). The Granite meaning-search model is not bundled; the app downloads it when the user switches meaning search on.

## What it does

- Installs to `%LOCALAPPDATA%\Programs\Kbach Search` (changeable on the Directory page) with no UAC prompt, except as noted under Prerequisite.
- Creates a Start Menu shortcut, an optional Desktop shortcut (unchecked on first install), and an HKCU Apps & Features entry (`...\Uninstall\KbachSearch`).
- Offers **Launch Kbach Search** on the last page. There is no startup option; Start with Windows is the app's own setting.
- Refuses to run on non-x64 Windows, and refuses a drive root as install folder.
- Supports `/S` (silent) and `/D=<dir>` (last argument, unquoted). Silent failures set exit code 3 (not x64), 4 (bad folder), 5 (app running), 6 (prerequisite missing).
- Supports `/S /UPDATE /D=<dir>`, the update mode the app uses to update itself. See [Update mode](#update-mode).

## Ownership and safety

- Setup writes `install-manifest.txt` into the install folder, listing every payload file and directory. Upgrade and uninstall delete only those entries: one `Delete` per file and a non-recursive `RMDir` per directory, under the install folder. Manifest lines containing `..`, `:`, wildcards, or a rooted path are skipped. Extra files a user puts in the folder are left behind, and so is the folder itself when it is not empty. There is no recursive delete.
- Settings in `%APPDATA%\kbach-search` and indexes and logs in `%LOCALAPPDATA%\kbach-search` are preserved.
- Reinstall or upgrade over the same folder first removes the previous version's manifest entries, then copies the new files. If the folder changed, the old folder's owned files and uninstaller are removed too. A failure mid-copy leaves a partial install; run setup again.
- Setup and uninstall never kill processes. They try to create the app's single-instance mutex (`Local\kbach-search-instance`); if the app already holds it, they ask the user to choose Quit from the tray and Retry (silent mode exits with code 5).
- Autostart belongs to the app (`HKCU\...\Run\kbach-search`, value `"<exe>" --background`). Setup never creates it. On upgrade, an existing value that points at this install (or the previous install folder) is rewritten to the new path, keeping the user's choice. A value pointing elsewhere, such as a portable copy, is left alone. Uninstall deletes the value only if it points at the uninstalled exe.
- Uninstall removes the Desktop shortcut by name (`Kbach Search.lnk`).
- Uninstall deletes what the app downloaded: the meaning model in `%LOCALAPPDATA%\kbach-search\models\granite-r1-107m` and update installers in `%LOCALAPPDATA%\kbach-search\updates`. Indexes and logs stay.

## Update mode

The app starts setup as `setup.exe /S /UPDATE /D=<install folder>` and then quits. NSIS reads `/D=` only as the last argument and takes the rest of the command line as the folder, spaces included. It also removes `/D=...` before setup reads `/UPDATE`. The app passes the folder unquoted with Rust's `raw_arg`.

In update mode, setup does these steps:

1. Waits up to 30 seconds until the app's instance mutex is free and `kbach-search.exe` opens for writing. Setup changes no file while it waits.
2. Stops with code 5 if the mutex or executable remains locked, then runs the normal prerequisite checks otherwise.
3. Installs over the same folder, as any upgrade does. The Desktop shortcut choice, the Run value, settings, indexes, history, and files that setup does not own are kept.
4. Starts the app again. If setup failed, it starts the copy that is still there with `--update-failed <exit code>`. The app shows the failure on the About page and waits for the user to retry.

A plain `/S` install never starts the app. See [App updates](releases.md#app-updates) for how the app finds and checks the installer.

## Prerequisite: Visual C++ runtime

`kbach-search.exe` imports `VCRUNTIME140.dll` and `onnxruntime.dll` imports `MSVCP140.dll`, `MSVCP140_1.dll` and `VCRUNTIME140_1.dll`. These are not part of Windows and are not in the payload. The installer bundles Microsoft's `vc_redist.x64.exe` (about 25 MB). When `HKLM\SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64` does not report a version at least as new as the bundled redistributable, setup runs it before copying any file. That step shows one UAC prompt. If it fails or is declined, setup stops with nothing installed. The build reads the bundled executable's version resource and setup compares all four version components. Portable ZIP users must install the same redistributable themselves.

## Build

Third-party files (ONNX Runtime, DirectML, PDFium, portable NSIS) are pinned by URL and SHA-256 in `packaging/windows/inputs.txt`. `scripts/lib/fetch-input.sh` downloads each one once into `~/.cache/kbach-search/inputs/<sha256>/` and verifies it. To change a version, edit that table.

There are three ways to build:

- **CI.** The `windows-installer` workflow runs on pull requests, pushes to `main`, `v*` tags and on demand (Actions, Run workflow). It validates versions, builds, runs workspace tests, verifies, runs the install/uninstall smoke test and uploads the setup exe, its `.sha256` and the ZIP as the `kbach-search-windows-x64` artifact. Branch builds use zlib (`--fast`) and tags use solid LZMA. Successful tag pushes also publish versioned downloads in a GitHub Release; see [Releases](releases.md).
- **Windows.** Run `powershell -ExecutionPolicy Bypass -File scripts/windows/bootstrap.ps1` once. It installs VS 2022 Build Tools (C++ workload, about 6 GB, one UAC prompt) and Rust (user install) when they are missing. `-Check` only reports. 7-Zip is required. NSIS is optional, because without it the pinned portable NSIS is used. Then run `bash scripts/package-windows.sh` in Git Bash.
- **Linux.** `scripts/package-windows.sh` cross-compiles with `cargo xwin` and needs `7z` and `makensis` on PATH.

```sh
./scripts/package-windows.sh [--fast]             # Rust build, ZIP, staged payload, installer if makensis is found
KBACH_INSTALLER=0 ./scripts/package-windows.sh    # ZIP only
./scripts/package-windows-installer.sh            # installer only, from the existing dist/ staging (no Rust rebuild)
./scripts/package-windows-installer.sh --fast     # zlib instead of solid LZMA, much quicker test build
```

Installer options: `--payload DIR`, `--output FILE`. Environment: `MAKENSIS`, `KBACH_VCREDIST` (path of `vc_redist.x64.exe`; default is a one-time download from `https://aka.ms/vs/17/release/vc_redist.x64.exe` into `~/.cache/kbach-search/vc_redist/`), `KBACH_VCREDIST_SHA256` (pin it; otherwise the download is trusted over TLS only). Set `KBACH_VCREDIST` for an offline build. If `makensis` is not a normal install, also set `NSISDIR` to its `share/nsis`.

Packaging fails before compiling when a required file is missing, an exe or DLL is not x64 PE, the payload still bundles a `models/` folder, the payload has symlinks or file names outside `[A-Za-z0-9._ /-]`, the Cargo version is not `x.y.z`, or `VERSION.txt` in the payload differs from the Cargo version. The installer version comes from `[workspace.package].version` in root `Cargo.toml`. A payload staged before `VERSION.txt` existed only gets a warning. Output is `dist/kbach-search-windows-x64-setup.exe` plus a `.sha256` file. A full LZMA build of the payload (about 45 MB now that the model is downloaded on demand) takes a while.

## Verify

```sh
./scripts/verify-windows-installer.sh [installer] [payload-dir]
```

Unpacks the installer with `7z` and checks that the embedded files equal the payload, the manifest lists exactly the payload, and the redistributable and uninstaller are present. This is static; nothing runs. Windows 7-Zip does not decode the NSIS script, so on Windows it cannot see `uninstall.exe` and skips that one check.

`scripts/windows/smoke-installer.ps1 [-Installer path]` runs setup silently into a temp folder, checks the files, `--version`, and the Apps entry, then uninstalls and checks that everything is gone. It refuses to run when Kbach Search is already installed, so use it on a clean machine. CI runs it on every build.

`scripts/windows/verify-update-handoff.ps1 [-Cargo <cargo or a wrapper script>]` checks update mode with the app's own handoff code. It builds isolated 1.0.0 and 2.0.0 setups around a stub app. They use their own name, uninstall key, Run value and instance mutex, so the script is safe next to a real install. It checks that setup changes nothing while the mutex is held and gives up with code 5 if the mutex stays held. Otherwise setup must update the same folder, a path with a space, keep a user file, remove files that only the old version owned, and start the app once. The script needs NSIS and the cached `vc_redist.x64.exe`. It refuses to run when the installed VC++ runtime is older than the bundled one, because setup would then ask for elevation.

## Windows runtime checklist

Not yet run on Windows. Use a clean x64 user account or VM, once without and once with the VC++ runtime.

1. Run setup. Without the runtime, expect a UAC prompt for the redistributable, then the wizard continues. Declining must stop with nothing installed.
2. Check `%LOCALAPPDATA%\Programs\Kbach Search`, the Start Menu shortcut, the optional Desktop shortcut, and the entry in Settings, Apps, Installed apps with the right version and size.
3. Launch from the finish page. Expect the launcher and tray icon, which proves the DLL set loads.
4. Enable Start with Windows in the app. Run setup again over the same folder while the app is open: expect the Quit and Retry prompt and no killed process. Quit, Retry, finish. Expect the Run value unchanged and AppData config and index intact.
5. Reinstall into a different folder. Expect the old folder's owned files gone and the Run value repointed.
6. Run `setup.exe /S` and `setup.exe /S /D=C:\Temp\ks`. Expect no UI, exit code 0, files in place.
7. Uninstall from Apps while the app runs: expect the prompt. Quit it, then uninstall. Expect shortcuts, registry key and Run value removed, an extra file placed in the install folder left behind, and the indexes and logs in `%LOCALAPPDATA%\kbach-search` untouched.
8. On 32-bit Windows, expect the x64 refusal. ARM64 emulation is untested.

## Signing limits

The installer, `uninstall.exe` and `kbach-search.exe` are unsigned. SmartScreen will warn about an unknown publisher, and the Publisher shown in Apps is plain text. Signing needs an Authenticode certificate, for example `osslsigncode` on the finished setup exe. Sign `kbach-search.exe` before packaging so the payload carries the signature. The build scripts sign nothing, and `uninstall.exe` is generated inside the installer, so it stays unsigned unless the installer adds NSIS uninstaller signing.
