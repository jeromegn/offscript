#!/usr/bin/env bash
# Build QuickJS-NG to Wasm the way Bowser's scripts/build-page-quickjs.sh does
# (wasm32-unknown-unknown, -O2, its patched quickjs.c, shim.c and wasi-libc), with
# bench/qjs-wasm/runtime.c as the embedding. Reads, never modifies, the Bowser
# checkout ($BOWSER_DIR, default /data/src/github.com/jeromegn/bowser).
# Needs a clang with the wasm32 target and wasm-ld: $CLANG and $WASM_LD, else
# the first ones found on PATH or in /nix/store.
#   bench/qjs-wasm/build.sh   ->   target/tools/quickjs-wasm/quickjs.wasm
set -euo pipefail
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd -- "$here/../.." && pwd)"
bowser="${BOWSER_DIR:-/data/src/github.com/jeromegn/bowser}"
vendor="$bowser/vendor/page-quickjs"
[[ -f "$vendor/quickjs/quickjs.c" ]] || { echo "qjs-wasm: no $vendor/quickjs/quickjs.c; set BOWSER_DIR" >&2; exit 1; }
cc="${CLANG:-}"
if [[ -z "$cc" ]]; then
    for candidate in clang /nix/store/*-clang-[0-9]*/bin/clang; do
        if "$candidate" --print-targets 2>/dev/null | grep -q wasm32; then cc="$candidate"; break; fi
    done
fi
[[ -n "$cc" ]] || { echo "qjs-wasm: no clang with the wasm32 target; set CLANG" >&2; exit 1; }
ld="${WASM_LD:-$(command -v wasm-ld || ls /nix/store/*-lld-[0-9]*/bin/wasm-ld 2>/dev/null | head -1)}"
[[ -x "$ld" ]] || { echo "qjs-wasm: no wasm-ld; set WASM_LD" >&2; exit 1; }
out="$root/target/tools/quickjs-wasm"
mkdir -p "$out/obj"
flags=(--target=wasm32-unknown-unknown -O2 -DNDEBUG -D_GNU_SOURCE -DEMSCRIPTEN=1 -DFE_DOWNWARD=0 -DFE_UPWARD=0
    -ffunction-sections -fdata-sections -w -I "$vendor/quickjs" -isystem "$vendor/wasi-libc/include")
for source in quickjs libregexp libunicode dtoa; do
    "$cc" "${flags[@]}" -c "$vendor/quickjs/$source.c" -o "$out/obj/$source.o"
done
"$cc" "${flags[@]}" -c "$bowser/guest/page-quickjs/shim.c" -o "$out/obj/shim.o"
"$cc" "${flags[@]}" -c "$here/runtime.c" -o "$out/obj/runtime.o"
"$ld" --no-entry --gc-sections --export-memory --export-table --stack-first -z stack-size=1048576 \
    --initial-memory=4194304 --max-memory=536870912 \
    "$out/obj/runtime.o" "$out/obj/quickjs.o" "$out/obj/libregexp.o" "$out/obj/libunicode.o" "$out/obj/dtoa.o" \
    "$out/obj/shim.o" "$vendor/wasi-libc/lib/libc.a" -o "$out/quickjs.wasm"
printf 'Built %s (%s bytes)\n' "$out/quickjs.wasm" "$(wc -c < "$out/quickjs.wasm")"
