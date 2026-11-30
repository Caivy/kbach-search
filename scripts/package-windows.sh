#!/usr/bin/env bash
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
cd "$repo/kbach-rs"
mkdir -p target/x86_64-pc-windows-msvc/release/build/{examples,deps}
cargo xwin build --release -p kbach-search --target x86_64-pc-windows-msvc
stage="$repo/dist/kbach-search-windows-x64"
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
    python3 - "$runtime_cache" <<'PYTHON'
import zipfile,sys,pathlib
base=pathlib.Path(sys.argv[1])
with zipfile.ZipFile(base/'runtime.zip') as z:
 for name in z.namelist():
  if name.startswith('runtimes/win-x64/native/') and name.endswith('.dll'):
   (base/pathlib.Path(name).name).write_bytes(z.read(name))
PYTHON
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
cat > "$stage/README.txt" <<'TEXT'
kbach-search preview
Unzip the complete folder and run kbach-search.exe. Choose search locations in Settings and Start indexing.
Press Ctrl twice to summon. The tray menu provides Open, Settings, Reindex, Quit.
Renderer override: set SLINT_BACKEND=winit-software if the default GPU renderer cannot start.
Logs: %LOCALAPPDATA%\kbach-search\logs\launcher.log
This preview is incomplete; see docs/verification/phase-c.md in the source repository.
TEXT
cd "$repo/dist"
python3 - "$stage" <<'PY'
import shutil,sys
shutil.make_archive('kbach-search-windows-x64','zip',sys.argv[1])
PY
