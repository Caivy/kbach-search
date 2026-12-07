# Versions and GitHub Releases

The current version is **0.1.3**. `Cargo.toml` at the repository root is the
single source of truth: every crate inherits `[workspace.package].version`.
The executable's `--version`, portable `VERSION.txt`, installer metadata and
Windows uninstall entry use that same version.

Use stable semantic versions and matching Git tags: `0.1.0` becomes `v0.1.0`.
Use a patch bump for fixes (`0.1.1`), a minor bump for features (`0.2.0`), and
reserve `1.0.0` for the first stable compatibility contract. Before 1.0, put
breaking changes in minor releases and describe them in the release notes.
Prerelease suffixes are not supported by the Windows installer flow yet.
Each numeric component must be at most 65535.

## CI

The `windows-installer` workflow runs on pull requests, pushes of `v*` tags, and
manual dispatch. It does not run on pushes to `main`: branch protection requires
its `build` check to pass on a pull request that is up to date with `main`, so
the tree that merges has already been built and tested. It checks the workspace and lockfile versions,
builds the Windows x64 package, runs workspace tests with the bundled runtimes,
verifies installer contents, and smoke-tests installation and uninstallation.
The three existing build files remain available as an Actions artifact.

Only a **tag push** publishes a GitHub Release, after every build check passes.
Manual runs and branch pushes never publish. A tag that differs from the
workspace version fails before building. The release job uses GitHub's built-in
`GITHUB_TOKEN` with `contents: write`; no personal access token is needed.
GitHub Actions must be enabled in the repository, and organization policy must
allow that permission.

## Publish v0.1.0

First merge the release workflow and version changes into `main` through a pull
request whose `build` check passed. Then run from a clean checkout:

```sh
git switch main
git pull --ff-only origin main
python scripts/check-version.py --tag v0.1.0
git tag -a v0.1.0 -m "Kbach Search v0.1.0"
git push origin v0.1.0
```

Python 3.11 or newer is required for the version check. The tag points to the
exact source being released; never move or reuse a published version tag.

The workflow generates release notes from GitHub's commit/PR history and
publishes these downloads under `Kbach Search v0.1.0`:

- `kbach-search-0.1.0-windows-x64-setup.exe`
- `kbach-search-0.1.0-windows-x64.zip`
- `SHA256SUMS` covering both downloads

The release is created as a draft, assets are uploaded, and only then is it
published. If an upload fails, rerun the failed job to finish the draft.
Published releases are never overwritten by a rerun. If the build fails, fix
the source and cut a new version/tag. Releases currently use the existing
unsigned installer; this workflow does not add a signing certificate.

## Next release

1. Change only `[workspace.package].version` in root `Cargo.toml`, for example
   to `0.1.1`.
2. Run `cargo check --workspace` to update workspace entries in `Cargo.lock`.
3. Run `python scripts/check-version.py --tag v0.1.1`.
4. Commit both `Cargo.toml` and `Cargo.lock` in a pull request, and merge it once
   its `build` check passes.
5. Create and push an annotated `v0.1.1` tag using the commands above with the
   new version.

Branch protection on `main` requires the `build` check from the
`windows-installer` workflow and requires branches to be up to date before
merging. Without the up-to-date rule, a merge could land an untested tree. Restrict creation and deletion of `v*` tags to release maintainers
using a GitHub tag ruleset if the repository has multiple writers.

## App updates

The app checks this repository's GitHub Releases once,
10 seconds after it starts. **Options › About** shows the result under
**Updates** and has a **Check for updates** button. When a newer release is
available, the launcher footer shows **Version X.Y.Z available**, which opens
that page. A failed startup check shows nothing, whatever the cause.

The check reads `https://api.github.com/repos/Caivy/kbach-search/releases?per_page=10`
without a token. GitHub allows 60 such requests an hour per IP address, shared
by everything on that address. When the limit is used up, GitHub answers
HTTP 403 and a manual check tells the user to try again later.

The app offers the numerically newest release that meets every rule below, and
only when it is newer than the running version:

- The release is published. Drafts and prereleases are skipped.
- The tag is `v` followed by a stable version without leading zeros, such as `v0.2.0`.
- The release has exactly one `kbach-search-<version>-windows-x64-setup.exe`
  and exactly one `SHA256SUMS`, both fully uploaded.
- Both download URLs are `https://github.com/Caivy/kbach-search/releases/download/v<version>/<name>`.
- `SHA256SUMS` is at most 64 KiB, and the installer at most 1 GiB.

If the newest release breaks a rule, a manual check reports the error and no
older release is offered. The release workflow above produces these assets.
When you change the workflow, keep the asset names, the `sha256sum` line
format, and the draft-then-publish order.

**Update and restart** downloads `SHA256SUMS` and the installer with
`curl.exe` into `%LOCALAPPDATA%\kbach-search\updates\`. Redirects must stay on
HTTPS. The app starts setup only when the installer's SHA-256 matches its line
in `SHA256SUMS`. It runs `setup.exe /S /UPDATE /D=<install folder>` and quits.
Setup waits for the app to exit, updates the same folder, and starts the app
again. If Setup fails, the existing app restarts with the failure reason on
the About page. A stalled download stops and offers **Try again**. Downloads
from separate app runs use separate folders so an unfinished transfer cannot
corrupt a later attempt. See [update mode](windows-installer.md#update-mode)
for the setup side.

Only a copy that setup installed updates itself. The app compares its own
folder with `InstallLocation` under `HKCU\...\Uninstall\KbachSearch`. A
portable or development copy shows **Open release page** instead, so it never
becomes a second, per-user install.

`SHA256SUMS` comes from the same release as the installer. The checksum proves
that the download is complete and unchanged. It does not prove who built the
release, because releases are unsigned.

To check the handoff on Windows without touching an installed copy, run:

```sh
powershell -File scripts/windows/verify-update-handoff.ps1
```
