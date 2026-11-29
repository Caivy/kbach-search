#!/usr/bin/env bash
# Embedding throughput by thread count / core set. Usage: scripts/bench-embed.sh <folder> [runs]
# Indexes <folder> into a throwaway DB per config and prints passages/s. Needs the model downloaded.
set -euo pipefail
folder=$1; runs=${2:-2}
here="$(cd "$(dirname "$0")/.." && pwd)"; bin="$here/target/release/kbach-rs"
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
for cfg in "16:0-15" "8:0-7" "4:0,2,4,6" "12:0-11" "8:8-15" "4:0-3"; do
  t=${cfg%%:*}; cpus=${cfg#*:}
  for r in $(seq "$runs"); do
    rm -f "$tmp"/db*
    out=$(KBACH_THREADS=$t taskset -c "$cpus" "$bin" index "$folder" --db "$tmp/db" 2>/dev/null | grep -o 'embedded now=.*/s)')
    echo "threads=$t cpus=$cpus run=$r: $out"
  done
done
