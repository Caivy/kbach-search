#!/usr/bin/env bash
# Rebuild vendor/: the crates.io llama-cpp-sys-2 0.1.161 crate with its llama.cpp sources swapped for
# llama.cpp commit cd959bae (the commit llama-cpp-rs main pins, 2026-11-04), plus llama-cpp-2 0.1.161 with
# the one struct-literal fix main also has (llama_perf_context_data gained n_reallocs_same/_diff).
# 0.1.161's own llama.cpp predates the `gemma-embedding2` architecture of ggml-org's EmbeddingGemma 2 GGUF.
# Safe to rerun: it rebuilds the vendor folder from scratch. Needs network once (~40 MB tarball).
set -euo pipefail
LLAMA_SHA=cd959bae99ff4bed22bef2604f45241c09bbb8c8
SYS_VER=0.1.161
here="$(cd "$(dirname "$0")/.." && pwd)"
dst="$here/vendor/llama-cpp-sys-2"
tmp="$(mktemp -d)"; trap 'rm -rf "$tmp"' EXIT

curl -fsSL "https://crates.io/api/v1/crates/llama-cpp-sys-2/$SYS_VER/download" -A kbach-rs-vendor | tar xz -C "$tmp"
curl -fsSL "https://codeload.github.com/ggml-org/llama.cpp/tar.gz/$LLAMA_SHA" | tar xz -C "$tmp"
crate="$tmp/llama-cpp-sys-2-$SYS_VER"; up="$tmp/llama.cpp-$LLAMA_SHA"

# Same file set the crate packages (its Cargo.toml `include` list), taken from the newer llama.cpp.
rm -rf "$crate/llama.cpp"; mkdir -p "$crate/llama.cpp/tools"
for p in ggml include common src vendor pocs cmake CMakeLists.txt convert_hf_to_gguf.py LICENSE tools/CMakeLists.txt; do
  cp -r "$up/$p" "$crate/llama.cpp/$p"
done
(cd "$up" && find tools/mtmd \( -name '*.h' -o -name '*.cpp' -o -name CMakeLists.txt \) -print0 | cpio -0pdm --quiet "$crate/llama.cpp")
rm -f "$crate/Cargo.toml.orig" "$crate/.cargo_vcs_info.json"
echo "$LLAMA_SHA" > "$crate/LLAMA_CPP_COMMIT"

rm -rf "$dst"; mkdir -p "$(dirname "$dst")"; mv "$crate" "$dst"

curl -fsSL "https://crates.io/api/v1/crates/llama-cpp-2/$SYS_VER/download" -A kbach-rs-vendor | tar xz -C "$tmp"
safe="$tmp/llama-cpp-2-$SYS_VER"
python3 - "$safe/src/timing.rs" <<'PY'
import sys
p = sys.argv[1]; s = open(p).read()
old = "                n_reused,\n            },"
assert s.count(old) == 1, "timing.rs changed upstream; re-check the patch"
open(p, "w").write(s.replace(old, "                n_reused,\n                n_reallocs_same: 0,\n                n_reallocs_diff: 0,\n            },"))
PY
rm -f "$safe/Cargo.toml.orig" "$safe/.cargo_vcs_info.json"
rm -rf "$here/vendor/llama-cpp-2"; mv "$safe" "$here/vendor/llama-cpp-2"
du -sh "$here"/vendor/*
