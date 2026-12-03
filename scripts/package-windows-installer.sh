#!/usr/bin/env bash
# Build the offline per-user Windows x64 installer from the staged payload.
#
#   scripts/package-windows-installer.sh [--payload DIR] [--output FILE] [--fast]
#
# Defaults: payload dist/kbach-search-windows-x64 (written by package-windows.sh),
# output dist/kbach-search-windows-x64-setup.exe. --fast uses zlib for quick test
# builds. No Rust build happens here, so it can run on an existing staging dir.
#
# Environment:
#   MAKENSIS               makensis binary (default: makensis on PATH, then the usual
#                          install folders; on Windows, then the pinned NSIS zip)
#   KBACH_VCREDIST         path to vc_redist.x64.exe to bundle (default: cached download)
#   KBACH_VCREDIST_SHA256  if set, the redistributable must match this SHA-256
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
cd "$repo"
source scripts/lib/fetch-input.sh

payload=$repo/dist/kbach-search-windows-x64
output=$repo/dist/kbach-search-windows-x64-setup.exe
fast=()
while (($#)); do
    case $1 in
        --payload) payload=$(realpath "$2"); shift 2 ;;
        --output) output=$(realpath -m "$2"); shift 2 ;;
        --fast) fast=(-DFAST_COMPRESSION); shift ;;
        *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
done
die() { echo "package-windows-installer: $*" >&2; exit 1; }

makensis=$(find_makensis) || die "makensis not found (install NSIS 3.x or set MAKENSIS)"

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' kbach-search/Cargo.toml | head -n1)
[[ $version =~ ^([0-9]+)\.([0-9]+)\.([0-9]+)$ ]] || die "kbach-search/Cargo.toml version '$version' is not x.y.z"
for part in "${BASH_REMATCH[@]:1}"; do ((part <= 65535)) || die "version part $part exceeds 65535"; done

[[ -d $payload ]] || die "payload directory not found: $payload (run scripts/package-windows.sh first)"
is_pe_x64() { # PE header with machine 0x8664
    local f=$1 off
    [[ $(head -c2 "$f") == MZ ]] || return 1
    off=$(od -An -tu4 -j60 -N4 "$f" | tr -d ' ')
    [[ $(od -An -tx1 -j$((off + 4)) -N2 "$f" | tr -d ' ') == 6486 ]]
}
required=(
    kbach-search.exe onnxruntime.dll onnxruntime_providers_shared.dll DirectML.dll pdfium.dll
    PDFium-LICENSE.txt README.txt
    fonts/Inter.ttf fonts/NotoSansKhmer.ttf
    models/granite-r1-107m/model.onnx models/granite-r1-107m/tokenizer.json
)
for f in "${required[@]}"; do [[ -f $payload/$f ]] || die "payload is missing $f"; done
for f in kbach-search.exe onnxruntime.dll onnxruntime_providers_shared.dll DirectML.dll pdfium.dll; do
    is_pe_x64 "$payload/$f" || die "$f is not a Windows x64 PE file"
done
(($(stat -c %s "$payload/models/granite-r1-107m/model.onnx") > 1000000)) || die "model.onnx looks truncated"
[[ -z $(find "$payload" ! -type f ! -type d -print -quit) ]] || die "payload contains symlinks or special files"
bad=$(cd "$payload" && find . -mindepth 1 | sed 's#^\./##' | grep -Ev '^[A-Za-z0-9._ /-]+$' || true)
[[ -z $bad ]] || die "payload has file names the installer script does not accept: $bad"
if [[ -f $payload/VERSION.txt ]]; then
    [[ $(tr -d '\r\n' <"$payload/VERSION.txt") == "$version" ]] ||
        die "payload VERSION.txt ($(cat "$payload/VERSION.txt")) does not match Cargo version $version; restage with package-windows.sh"
else
    echo "warning: payload has no VERSION.txt; version $version comes from Cargo.toml only" >&2
fi

vcredist=${KBACH_VCREDIST:-${XDG_CACHE_HOME:-$HOME/.cache}/kbach-search/vc_redist/vc_redist.x64.exe}
if [[ ! -f $vcredist ]]; then
    [[ -z ${KBACH_VCREDIST:-} ]] || die "KBACH_VCREDIST not found: $vcredist"
    mkdir -p "$(dirname "$vcredist")"
    curl -fL https://aka.ms/vs/17/release/vc_redist.x64.exe -o "$vcredist.part"
    mv "$vcredist.part" "$vcredist"
fi
# The x64 redistributable is a 32-bit Burn bootstrapper, so only check it is a PE file.
[[ $(head -c2 "$vcredist") == MZ ]] || die "$vcredist is not a Windows executable"
(($(stat -c %s "$vcredist") > 5000000)) || die "$vcredist looks truncated"
vc_sha=$(sha256sum "$vcredist" | cut -d' ' -f1)
if [[ -n ${KBACH_VCREDIST_SHA256:-} && $vc_sha != "${KBACH_VCREDIST_SHA256,,}" ]]; then
    die "vc_redist.x64.exe SHA-256 $vc_sha does not match KBACH_VCREDIST_SHA256"
fi
echo "bundling vc_redist.x64.exe sha256=$vc_sha"

mkdir -p "$repo/dist"
work=$(mktemp -d "$repo/dist/.package-installer.XXXXXX")
trap 'rm -rf "$work"' EXIT
manifest=$work/install-manifest.txt
files_nsh=$work/payload-files.nsh
(
    cd "$payload"
    find . -type f | sed 's#^\./##' | LC_ALL=C sort | sed 's#/#\\#g; s#^#F|#'
    find . -mindepth 1 -type d | sed 's#^\./##' | LC_ALL=C sort -r | sed 's#/#\\#g; s#^#D|#'
) >"$manifest"
{
    last=
    while IFS= read -r rel; do
        dir=$(dirname "$rel")
        if [[ $dir != "$last" ]]; then
            if [[ $dir == . ]]; then echo 'SetOutPath "$INSTDIR"'; else echo "SetOutPath \"\$INSTDIR\\${dir//\//\\}\""; fi
            last=$dir
        fi
        echo "File \"$(winpath "$payload/$rel")\""
    done < <(cd "$payload" && find . -type f | sed 's#^\./##' | LC_ALL=C sort)
} >"$files_nsh"
est_kb=$(($(du -sk "$payload" | cut -f1)))

tmp_out=$work/kbach-search-windows-x64-setup.exe
# makensis is a native program: on Windows it takes Windows paths (winpath), also in FILES_NSH.
"$makensis" -V2 \
    "-DAPP_VERSION=$version" "-DOUT_FILE=$(winpath "$tmp_out")" "-DFILES_NSH=$(winpath "$files_nsh")" \
    "-DMANIFEST_FILE=$(winpath "$manifest")" "-DVCREDIST=$(winpath "$vcredist")" "-DEST_SIZE_KB=$est_kb" \
    "${fast[@]}" packaging/windows/installer.nsi
mkdir -p "$(dirname "$output")"
mv -f "$tmp_out" "$output"
(cd "$(dirname "$output")" && sha256sum "$(basename "$output")" >"$(basename "$output").sha256")
echo "wrote $output ($(du -h "$output" | cut -f1)), version $version"
