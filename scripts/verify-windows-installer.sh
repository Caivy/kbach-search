#!/usr/bin/env bash
# Static checks for a built installer, runnable with 7z on Linux or in Git Bash on Windows:
# the embedded files equal the staged payload, the manifest lists exactly those
# paths, and the VC++ redistributable is bundled. It does not run the installer.
#
#   scripts/verify-windows-installer.sh [INSTALLER] [PAYLOAD_DIR]
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
installer=${1:-$repo/dist/kbach-search-windows-x64-setup.exe}
payload=${2:-$repo/dist/kbach-search-windows-x64}
die() { echo "verify-windows-installer: FAIL: $*" >&2; exit 1; }
source "$repo/scripts/lib/fetch-input.sh"
sevenzip=$(find_7z) || die "7z not found"
[[ -f $installer ]] || die "installer not found: $installer"
[[ -d $payload ]] || die "payload not found: $payload"
[[ $(head -c2 "$installer") == MZ ]] || die "installer is not a PE file"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
"$sevenzip" x -y "-o$(winpath "$work/x")" "$(winpath "$installer")" >/dev/null || die "7z could not unpack the installer"

diff -rq -x install-manifest.txt -x uninstall.exe -x '$PLUGINSDIR' -x '[NSIS].nsi' "$payload" "$work/x" || die "embedded files differ from payload"
echo "ok: payload files identical"

manifest=$work/x/install-manifest.txt
[[ -f $manifest ]] || die "install-manifest.txt missing"
expected=$(cd "$payload" && { find . -type f | sed 's#^\./##' | LC_ALL=C sort | sed 's#/#\\#g; s#^#F|#'; find . -mindepth 1 -type d | sed 's#^\./##' | LC_ALL=C sort -r | sed 's#/#\\#g; s#^#D|#'; })
[[ $(cat "$manifest") == "$expected" ]] || die "manifest differs from payload"
if grep -Eq '\.\.|:|^[FD]\|\\' "$manifest"; then die "manifest has an unsafe path"; fi
echo "ok: manifest matches payload ($(wc -l <"$manifest") entries, no unsafe paths)"

redist=$work/x/\$PLUGINSDIR/vc_redist.x64.exe
[[ -s $redist ]] || die "vc_redist.x64.exe not bundled"
# uninstall.exe comes from the script's WriteUninstaller, so 7z shows it only when it
# decodes the script ([NSIS].nsi), as the Linux build does. Windows 7-Zip does not.
if [[ -e $work/x/[NSIS].nsi ]]; then
    [[ -s $work/x/uninstall.exe ]] || die "uninstall.exe not embedded"
    echo "ok: uninstall.exe embedded"
else
    echo "skip: this 7z does not decode NSIS scripts, so it cannot show uninstall.exe (smoke-installer.ps1 checks it)"
fi
echo "ok: vc_redist.x64.exe sha256=$(sha256sum "$redist" | cut -d' ' -f1)"
echo "PASS $installer"
