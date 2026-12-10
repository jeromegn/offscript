#!/usr/bin/env bash
# Build QuickJS-NG's qjs command for scripts/differential.py.
#
#   scripts/build-quickjs-ng.sh            target/tools/quickjs-ng/qjs
#   scripts/build-quickjs-ng.sh --bowser   target/tools/quickjs-ng-bowser/qjs
#
# The first is QuickJS-NG 0.16.2 as bundled, unmodified, by the crates.io
# rquickjs-sys 0.14.0 package (scripts/quickjs-ng-source.sh). The
# second follows Bowser's page engine (scripts/build-page-quickjs.sh in the
# Bowser checkout, $BOWSER_DIR or /data/src/github.com/jeromegn/bowser) as
# far as a native build can: Bowser's patched quickjs.c/quickjs.h, the same
# -DEMSCRIPTEN=1 (so no Atomics object), its 512 nested-frame cap (guarded
# by __wasm__ there), and musl's libm for the Math functions, since Bowser
# links wasi-libc, whose libm is musl's. $MUSL_LIBC names a static musl
# libc.a (default: one from the Nix store); without one the Math functions
# come from glibc and can differ in the last digit.
# Bellard's QuickJS: scripts/build-quickjs.sh.
set -euo pipefail
root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
source="$("$root/scripts/quickjs-ng-source.sh")"
bowser=0
[[ "${1:-}" == "--bowser" ]] && bowser=1
if (( ! bowser )); then
    out="$root/target/tools/quickjs-ng"
    mkdir -p "$out"
    cd "$source"
    cc -O2 -D_GNU_SOURCE -DQJS_BUILD_LIBC -I. -w -o "$out/qjs" \
        gen/repl.c gen/standalone.c qjs.c dtoa.c libregexp.c libunicode.c quickjs.c quickjs-libc.c \
        -lm -lpthread -ldl
    "$out/qjs" --help | head -1
    exit 0
fi

bowser_dir="${BOWSER_DIR:-/data/src/github.com/jeromegn/bowser}"
page="$bowser_dir/vendor/page-quickjs/quickjs"
[[ -f "$page/quickjs.c" ]] || { echo "build-quickjs-ng: no $page/quickjs.c; set BOWSER_DIR" >&2; exit 1; }
out="$root/target/tools/quickjs-ng-bowser"
work="$out/src"
rm -rf "$work"
mkdir -p "$work"
cp -r "$source"/*.c "$source"/*.h "$source/gen" "$work/"
cp "$page/quickjs.c" "$page/quickjs.h" "$work/"
# Bowser's frame cap and its bookkeeping are compiled only for Wasm.
sed -i 's/defined(__wasm__)/1/' "$work/quickjs.c"
cd "$work"
cc -O2 -D_GNU_SOURCE -DNDEBUG -DEMSCRIPTEN=1 -I. -w -c quickjs.c -o quickjs.o
musl="${MUSL_LIBC:-$(ls /nix/store/*-musl-1.2.5/lib/libc.a 2>/dev/null | head -1 || true)}"
math=()
if [[ -n "$musl" && -f "$musl" ]]; then
    # musl's implementations of the libm functions quickjs.o calls, with
    # every other symbol of the partial link made local.
    used=$(nm quickjs.o | awk '$1 == "U" {print $2}' | grep -xE 'a?(cos|sin|tan)h?|atan2|cbrt|ceil|exp|expm1|floor|fmod|hypot|log|log10|log1p|log2|lrint|pow|round|sqrt|trunc' || true)
    printf '%s\n' $used > keep.txt
    ld -r $(printf -- '-u %s ' $used) -o musl-math-raw.o --start-group "$musl" --end-group
    objcopy --keep-global-symbols=keep.txt musl-math-raw.o musl-math.o
    math=(musl-math.o)
    echo "build-quickjs-ng: Math functions from $musl"
else
    echo "build-quickjs-ng: no musl libc.a; Math functions come from glibc" >&2
fi
cc -O2 -D_GNU_SOURCE -DQJS_BUILD_LIBC -I. -w -o "$out/qjs" \
    gen/repl.c gen/standalone.c qjs.c dtoa.c libregexp.c libunicode.c quickjs.o quickjs-libc.c \
    "${math[@]}" -lm -lpthread -ldl
"$out/qjs" --help | head -1
