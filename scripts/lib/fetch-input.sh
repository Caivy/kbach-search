# Sourced by the Windows packaging scripts. Fetches pinned inputs listed in
# packaging/windows/inputs.txt and finds the build tools on Linux or Git Bash.
#
#   fetch_input NAME   print the local path of input NAME, downloading, verifying
#                      and extracting it into the cache first when needed
#   find_7z            print the 7-Zip command
#   find_makensis      print the makensis command (on Windows, falls back to the
#                      pinned NSIS zip)
#   winpath PATH       print PATH in the form native Windows tools accept
#
# Cache: ${XDG_CACHE_HOME:-$HOME/.cache}/kbach-search/inputs/<sha256>/. Every file
# lands on a .part path first and is renamed only once complete and verified, so
# an interrupted run is simply rerun.

kbach_inputs_table=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)/packaging/windows/inputs.txt
kbach_inputs_cache=${XDG_CACHE_HOME:-$HOME/.cache}/kbach-search/inputs

is_windows_host() { case $(uname -s) in MINGW* | MSYS* | CYGWIN*) return 0 ;; *) return 1 ;; esac; }

winpath() { if command -v cygpath >/dev/null; then cygpath -w "$1"; else printf '%s\n' "$1"; fi; }

find_7z() {
    local c
    for c in 7z 7za "/c/Program Files/7-Zip/7z.exe"; do
        command -v "$c" >/dev/null && { printf '%s\n' "$c"; return; }
    done
    echo "fetch-input: 7z not found (install 7-Zip)" >&2
    return 1
}

fetch_input() {
    local want=$1 name sha url member rest dir file
    while read -r name sha url member rest; do
        [[ $name == "$want" ]] && break
    done < <(grep -Ev '^[[:space:]]*(#|$)' "$kbach_inputs_table")
    [[ $name == "$want" ]] || { echo "fetch-input: no input '$want' in $kbach_inputs_table" >&2; return 1; }
    dir=$kbach_inputs_cache/$sha
    file=$dir/${member:+archive}
    [[ -n $member ]] || file=$dir/$name
    mkdir -p "$dir"
    if [[ ! -f $file ]]; then
        echo "fetch-input: downloading $want from $url" >&2
        curl -fL --retry 5 --retry-all-errors -o "$file.part" "$url" >&2 || return 1
        local got
        got=$(sha256sum "$file.part" | cut -d' ' -f1)
        if [[ $got != "$sha" ]]; then
            rm -f "$file.part"
            echo "fetch-input: $want SHA-256 is $got, expected $sha" >&2
            return 1
        fi
        mv -f "$file.part" "$file"
    fi
    [[ -n $member ]] || { printf '%s\n' "$file"; return; }
    local out=$dir/$member
    if [[ ! -f $out ]]; then
        mkdir -p "$(dirname "$out")"
        if [[ $(od -An -tx1 -N2 "$file" | tr -d ' ') == 1f8b ]]; then
            tar -xzOf "$file" "$member" >"$out.part"
        elif command -v unzip >/dev/null; then
            unzip -p "$file" "$member" >"$out.part"
        else
            "$(find_7z)" e -so "$(winpath "$file")" "$member" >"$out.part"
        fi || { rm -f "$out.part"; echo "fetch-input: cannot extract $member from $url" >&2; return 1; }
        [[ -s $out.part ]] || { rm -f "$out.part"; echo "fetch-input: $member is empty or missing in $url" >&2; return 1; }
        mv -f "$out.part" "$out"
    fi
    printf '%s\n' "$out"
}

find_makensis() {
    local c candidates=(makensis "/c/Program Files (x86)/NSIS/makensis.exe" "/c/Program Files/NSIS/makensis.exe")
    [[ -z ${MAKENSIS:-} ]] || candidates=("$MAKENSIS")
    for c in "${candidates[@]}"; do
        command -v "$c" >/dev/null && { printf '%s\n' "$c"; return; }
    done
    if [[ -n ${MAKENSIS:-} ]] || ! is_windows_host; then
        echo "fetch-input: makensis not found (install NSIS 3.x or set MAKENSIS)" >&2
        return 1
    fi
    # The portable makensis.exe is a stub that runs Bin/makensis.exe, so unpack the whole tree.
    local zip tree sevenzip
    zip=$(fetch_input nsis-3.11.zip) || return 1
    sevenzip=$(find_7z) || return 1
    tree=$(dirname "$zip")/tree
    if [[ ! -d $tree ]]; then
        rm -rf "$tree.part"
        "$sevenzip" x -y "-o$(winpath "$tree.part")" "$(winpath "$zip")" >/dev/null || { rm -rf "$tree.part"; return 1; }
        mv "$tree.part" "$tree"
    fi
    printf '%s\n' "$tree/nsis-3.11/makensis.exe"
}
