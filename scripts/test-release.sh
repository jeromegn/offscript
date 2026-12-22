#!/usr/bin/env bash
# Smoke-test the files a CLI user receives. Supply the matching install.sh
# and .sha256 beside the archive. All writes go under a disposable home.
set -euo pipefail

if [[ $# != 1 ]]; then
    echo 'usage: scripts/test-release.sh path/to/offscript-VERSION-TARGET.tar.gz' >&2
    exit 2
fi
archive=$1
[[ $archive = /* ]] || archive="$PWD/$archive"
scripts=$(cd "$(dirname "$0")" && pwd)
smoke="$(mktemp -d)"
server_pid=
cleanup() {
    if [[ -n $server_pid ]]; then
        kill "$server_pid" 2>/dev/null || true
        wait "$server_pid" || true
    fi
    rm -rf "$smoke"
}
trap cleanup EXIT
cd "$smoke"
export HOME="$smoke" OFFSCRIPT_INSTALL_DIR="$smoke/cli bin" OFFSCRIPT_CACHE_DIR="$smoke/cache"
export PATH="$OFFSCRIPT_INSTALL_DIR:$PATH" OFFSCRIPT_OFFLINE=1
unset OFFSCRIPT_PRECOMPILED_DIR
sh "$(dirname "$archive")/install.sh" --from "$archive"
bin="$OFFSCRIPT_INSTALL_DIR/offscript"
version=$("$bin" --version)
echo "$version"
if [[ -n ${OFFSCRIPT_BUILD_REVISION:-} ]]; then
    [[ $version == *"revision $OFFSCRIPT_BUILD_REVISION;"* ]] || {
        echo "Expected revision $OFFSCRIPT_BUILD_REVISION" >&2
        exit 1
    }
fi

# Check the installed bytes, including all native dependencies. A static
# PIE still has a dynamic section, but needs no loader or shared libraries.
check_static_linux() {
    LC_ALL=C readelf -lW "$1" > headers.txt
    LC_ALL=C readelf -dW "$1" > dynamic.txt
    if grep -E '^[[:space:]]*INTERP[[:space:]]' headers.txt ||
       grep -E '\((NEEDED|RELR|RPATH|RUNPATH)\)' dynamic.txt; then
        echo "Expected static Linux executable without packed relocations: $1" >&2
        exit 1
    fi
}
if [[ $(uname -s) == Linux ]]; then
    triple="$(uname -m)-unknown-linux-musl"
    [[ $archive == *-"$triple".tar.gz && $version == *"; $triple;"* ]] || {
        echo "Expected a $triple release archive and executable" >&2
        exit 1
    }
    check_static_linux "$bin"
    case $(uname -m) in
        x86_64) alias_target=linux-x64 ;;
        aarch64) alias_target=linux-arm64 ;;
        *) echo 'Unsupported Linux release target' >&2; exit 1 ;;
    esac
    if [[ ${OFFSCRIPT_TEST_CONTAINERS:-0} == 1 ]]; then
        "$scripts/test-release-linux.sh" "$archive"
    fi
fi

# Exercise the installer embedded in the CLI. A bad update must leave the
# working copy intact, and reapplying the correct archive must be safe.
mkdir invalid
ln -s "$archive" "invalid/${archive##*/}"
echo 'broken' > "invalid/${archive##*/}.sha256"
if "$bin" upgrade --from "invalid/${archive##*/}" > upgrade.log 2>&1; then
    echo 'upgrade accepted a bad checksum' >&2
    exit 1
fi
grep -q 'checksum mismatch' upgrade.log || { cat upgrade.log >&2; exit 1; }
[[ $("$bin" --version) == "$version" ]]
OFFSCRIPT_INSTALL_DIR="$smoke/not-in-use" "$bin" upgrade --from "$archive"
[[ ! -e "$smoke/not-in-use/offscript" ]]
[[ $("$bin" --version) == "$version" ]]

"$bin" help run
"$bin" --help > help.txt
grep -q 'offscript serve' help.txt
if grep -q 'offscript vm' help.txt; then exit 1; fi
[[ $("$bin" -e 'console.log(42)') == 42 ]]
echo 'const k = {}; const m = new WeakMap([[k, 40]]); console.log(m.get(new WeakRef(k).deref()) + eval("1+1"));' > weak.js
OFFSCRIPT_TIER_STATS=1 "$bin" run weak.js > result.txt 2> tier.txt
grep -qx 42 result.txt
grep -q 'offscript-tier0: ' tier.txt || { cat tier.txt >&2; exit 1; }
# A build missing its embedded runtime would still pass the JS output test
# by compiling the runtime from scratch on first launch.
compgen -G "$OFFSCRIPT_CACHE_DIR/runtimes/runtime-embedded-index-*.json" >/dev/null || {
    echo 'Packaged CLI failed to load an embedded runtime index' >&2
    exit 1
}
# Check the platform default and XDG override independently of the test cache.
(
    unset OFFSCRIPT_CACHE_DIR XDG_CACHE_HOME OFFSCRIPT_TEST262_CACHE_DIR
    case $(uname -s) in
        Darwin) default="$HOME/Library/Caches/offscript" ;;
        Linux) default="$HOME/.cache/offscript" ;;
    esac
    [[ $("$bin" run weak.js) == 42 ]]
    compgen -G "$default/runtimes/runtime-embedded-index-*.json" >/dev/null
    export XDG_CACHE_HOME="$HOME/custom cache"
    [[ $("$bin" run weak.js) == 42 ]]
    compgen -G "$XDG_CACHE_HOME/offscript/runtimes/runtime-embedded-index-*.json" >/dev/null
)
echo 'function add(a: number, b: number): number { return a + b; } console.log(add(40, 2));' > hello.ts
[[ $("$bin" hello.ts) == 42 ]]
echo 'console.log(process.argv.slice(2).join(","));' > args.js
[[ $("$bin" run --node args.js -- --help -h) == '--help,-h' ]]

# Check both standalone entry points after removing their original sources.
echo 'console.log("hello from js", 1 + 2)' > hello.js
for lang in js ts; do
    if [[ $lang == ts && -n ${alias_target:-} ]]; then
        "$bin" compile --standalone "hello.$lang" --target "$alias_target" -o "./hello-$lang"
    else
        "$bin" compile --standalone "hello.$lang" -o "./hello-$lang"
    fi
    if [[ $(uname -s) == Linux ]]; then
        check_static_linux "./hello-$lang"
    fi
    rm "hello.$lang"
done
[[ $(./hello-js) == 'hello from js 3' ]]
[[ $(./hello-ts) == 42 ]]

# Promotion must preserve the actual module state and the active server.
echo 'let n = 0; export default { fetch() { return new Response(String(++n)); } };' > server.mjs
OFFSCRIPT_TIER_STATS=1 "$bin" serve server.mjs --listen 127.0.0.1:0 2> server.log &
server_pid=$!
for i in {1..300}; do
    url="$(sed -n 's/^Listening on \(http:[^ ]*\) .*/\1/p' server.log)"
    if [[ -n "$url" ]]; then break; fi
    kill -0 "$server_pid" || { cat server.log >&2; exit 1; }
    sleep 0.1
done
[[ -n "$url" ]] || { cat server.log >&2; exit 1; }
for i in {1..100}; do
    [[ $(curl --noproxy '*' -fsS --max-time 5 "$url/") == "$i" ]]
    if grep -q 'offscript-tier-up-install:' server.log; then break; fi
    sleep 0.05
done
grep -q 'offscript-tier-up-install:' server.log || { cat server.log >&2; exit 1; }
[[ $(curl --noproxy '*' -fsS --max-time 5 "$url/") == "$((i + 1))" ]]
echo 'Release archive passed'
