#!/usr/bin/env bash
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
cd "$repo"
mkdir -p target/x86_64-pc-windows-msvc/release/build/{examples,deps}
cargo xwin build --locked --release -p kbach-search --target x86_64-pc-windows-msvc
mkdir -p "$repo/dist"
work=$(mktemp -d "$repo/dist/.package-windows.XXXXXX")
trap 'rm -rf "$work"' EXIT
stage="$work/kbach-search-windows-x64"
mkdir -p "$stage/models/granite-r1-107m"
cp target/x86_64-pc-windows-msvc/release/kbach-search.exe "$stage/"
model=${KBACH_MODEL:-$HOME/.cache/kbach-rs/models/granite-r1-107m/model.onnx}
ln -f "$model" "$stage/models/granite-r1-107m/model.onnx" 2>/dev/null || cp "$model" "$stage/models/granite-r1-107m/model.onnx"
cp "$(dirname "$model")/tokenizer.json" "$stage/models/granite-r1-107m/"
cp -r kbach-search/fonts "$stage/"
runtime_cache="${XDG_CACHE_HOME:-$HOME/.cache}/kbach-search/ort-1.24.4"
mkdir -p "$runtime_cache"
if [[ ! -f "$runtime_cache/onnxruntime.dll" ]]; then
    curl -fL https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime.directml/1.24.4/microsoft.ml.onnxruntime.directml.1.24.4.nupkg -o "$runtime_cache/runtime.zip"
    unzip -jo "$runtime_cache/runtime.zip" 'runtimes/win-x64/native/*.dll' -d "$runtime_cache"
fi
cp "$runtime_cache/"*.dll "$stage/"
find "$HOME/.cache/ort.pyke.io/dfbin/x86_64-pc-windows-msvc" -name DirectML.dll -print -quit | xargs -r -I{} cp '{}' "$stage/"
# PDFium for PDF text and page previews; chromium/8125 matches pdfium-render's `pdfium_8125` API.
pdfium_cache="${XDG_CACHE_HOME:-$HOME/.cache}/kbach-search/pdfium-8125"
if [[ ! -f "$pdfium_cache/win/bin/pdfium.dll" ]]; then
    mkdir -p "$pdfium_cache/win"
    curl -fL https://github.com/bblanchon/pdfium-binaries/releases/download/chromium/8125/pdfium-win-x64.tgz -o "$pdfium_cache/win.tgz"
    tar -xzf "$pdfium_cache/win.tgz" -C "$pdfium_cache/win"
fi
cp "$pdfium_cache/win/bin/pdfium.dll" "$stage/"
cp "$pdfium_cache/win/LICENSE" "$stage/PDFium-LICENSE.txt"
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
(cd "$stage" && zip -qr "$work/kbach-search-windows-x64.zip" .)
rm -rf "$repo/dist/kbach-search-windows-x64"
mkdir -p "$repo/dist/kbach-search-windows-x64"
cp -a "$stage/." "$repo/dist/kbach-search-windows-x64/"
mv -f "$work/kbach-search-windows-x64.zip" "$repo/dist/"
case "${KBACH_INSTALLER:-auto}" in
    0) ;;
    1) "$repo/scripts/package-windows-installer.sh" ;;
    *) if command -v "${MAKENSIS:-makensis}" >/dev/null; then
           "$repo/scripts/package-windows-installer.sh"
       else
           echo "makensis not found; skipped the installer (portable ZIP is ready)" >&2
       fi ;;
esac
