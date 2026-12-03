#!/usr/bin/env bash
# Build kbach-search for Windows x64, stage dist/kbach-search-windows-x64/, zip it,
# and build the setup installer.
#
#   scripts/package-windows.sh [--fast]
#
# On Windows (Git Bash) this is a native MSVC build; elsewhere it cross-compiles
# with cargo xwin. Third-party files come from packaging/windows/inputs.txt.
# --fast passes zlib compression to the installer build.
#
# Environment:
#   KBACH_MODEL      model.onnx to bundle, with tokenizer.json beside it (default: pinned download)
#   KBACH_INSTALLER  1 build the installer, 0 skip it, auto (default) build it when makensis is found
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
cd "$repo"
source scripts/lib/fetch-input.sh
installer_args=()
while (($#)); do
    case $1 in
        --fast) installer_args+=(--fast); shift ;;
        *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
done
sevenzip=$(find_7z)

target=x86_64-pc-windows-msvc
if is_windows_host; then
    cargo build --locked --release -p kbach-search --target $target
else
    mkdir -p target/$target/release/build/{examples,deps}
    cargo xwin build --locked --release -p kbach-search --target $target
fi
mkdir -p "$repo/dist"
work=$(mktemp -d "$repo/dist/.package-windows.XXXXXX")
trap 'rm -rf "$work"' EXIT
stage="$work/kbach-search-windows-x64"
mkdir -p "$stage/models/granite-r1-107m"
cp target/$target/release/kbach-search.exe "$stage/"
if [[ -n ${KBACH_MODEL:-} ]]; then
    model=$KBACH_MODEL
    tokenizer=$(dirname "$model")/tokenizer.json
else
    model=$(fetch_input model.onnx)
    tokenizer=$(fetch_input tokenizer.json)
fi
ln -f "$model" "$stage/models/granite-r1-107m/model.onnx" 2>/dev/null || cp "$model" "$stage/models/granite-r1-107m/model.onnx"
cp "$tokenizer" "$stage/models/granite-r1-107m/tokenizer.json"
cp -r kbach-search/fonts "$stage/"
# PDFium chromium/8125 matches pdfium-render's `pdfium_8125` API.
for dll in onnxruntime.dll onnxruntime_providers_shared.dll DirectML.dll pdfium.dll; do
    cp "$(fetch_input $dll)" "$stage/$dll"
done
cp "$(fetch_input pdfium-license)" "$stage/PDFium-LICENSE.txt"
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' kbach-search/Cargo.toml | head -n1)
printf '%s\n' "$version" > "$stage/VERSION.txt"
cat > "$stage/README.txt" <<'TEXT'
kbach-search preview
Unzip the complete folder and run kbach-search.exe. Needs the Microsoft Visual C++ Redistributable (x64), which the setup installer bundles. Choose search locations in Settings and Start indexing.
Press Ctrl twice to summon. The tray menu provides Open, Settings, Reindex, Quit.
Renderer override: set SLINT_BACKEND=winit-software if the default GPU renderer cannot start.
Logs: %LOCALAPPDATA%\kbach-search\logs\launcher.log
This preview is incomplete; see docs/verification/phase-c.md in the source repository.
TEXT
(cd "$stage" && "$sevenzip" a -tzip -bd "$(winpath "$work/kbach-search-windows-x64.zip")" . >/dev/null)
rm -rf "$repo/dist/kbach-search-windows-x64"
mkdir -p "$repo/dist/kbach-search-windows-x64"
cp -a "$stage/." "$repo/dist/kbach-search-windows-x64/"
mv -f "$work/kbach-search-windows-x64.zip" "$repo/dist/"
case "${KBACH_INSTALLER:-auto}" in
    0) ;;
    1) "$repo/scripts/package-windows-installer.sh" "${installer_args[@]}" ;;
    *) if find_makensis >/dev/null; then
           "$repo/scripts/package-windows-installer.sh" "${installer_args[@]}"
       else
           echo "makensis not found; skipped the installer (portable ZIP is ready)" >&2
       fi ;;
esac
