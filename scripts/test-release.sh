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
unset OFFSCRIPT_PRECOMPILED_DIR OFFSCRIPT_TEST262_CACHE_DIR
sh "$(dirname "$archive")/install.sh" --from "$archive"
bin="$OFFSCRIPT_INSTALL_DIR/offscript"
for kind in script http http-crypto node; do
    runner="${bin}-runner-$kind"
    [[ -s $runner && ! -x $runner ]] || { echo "Missing runner data: $runner" >&2; exit 1; }
done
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
    for kind in script http http-crypto node; do
        check_static_linux "${bin}-runner-$kind"
    done
    case $(uname -m) in
        x86_64) alias_target=linux-x64 ;;
        aarch64) alias_target=linux-arm64 ;;
        *) echo 'Unsupported Linux release target' >&2; exit 1 ;;
    esac
    if [[ ${OFFSCRIPT_TEST_CONTAINERS:-0} == 1 ]]; then
        "$scripts/test-release-linux.sh" "$archive"
    fi
fi

# Check the emitted file, independent of CLI wording. The test fixtures
# are small enough that each should fit below the next runtime's size.
cli_bytes=$(wc -c < "$bin")
http_bytes=$(wc -c < "${bin}-runner-http")
crypto_bytes=$(wc -c < "${bin}-runner-http-crypto")
node_bytes=$(wc -c < "${bin}-runner-node")
compile_app() {
    local expected=$1 output=$2 bytes
    shift 2
    "$bin" compile "$@" -o "$output"
    bytes=$(wc -c < "$output")
    case "$expected" in
        script) (( bytes < http_bytes )) ;;
        http) (( bytes >= http_bytes && bytes < crypto_bytes )) ;;
        http-crypto) (( bytes >= crypto_bytes && bytes < cli_bytes )) ;;
        node) (( bytes >= node_bytes && bytes < cli_bytes )) ;;
        compiler) (( bytes >= cli_bytes )) ;;
        *) return 1 ;;
    esac || { echo "Unexpected file size for $output ($bytes bytes)" >&2; exit 1; }
}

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
# A stale companion must never become the generated executable. Reinstall
# the same version to restore broken and missing runtimes.
echo 'console.log(42)' > fallback.js
echo 'console.log(process.argv.slice(2).join(","));' > args.js
compile_app script ./plain-node --node fallback.js
[[ $(./plain-node) == 42 ]]
# Change one byte without changing the file length, exercising the hash check.
printf '\377' | dd of="${bin}-runner-script" bs=1 seek=8 conv=notrunc 2>/dev/null
printf '\377' | dd of="${bin}-runner-node" bs=1 seek=8 conv=notrunc 2>/dev/null
compile_app compiler ./node-fallback --node args.js
[[ $(./node-fallback --help -h) == '--help,-h' ]]
# When the script runtime fails verification, the HTTP runtime can
# still run the same script. With both unavailable, the CLI works alone.
compile_app http ./alternate fallback.js
[[ $(./alternate) == 42 ]]
rm "${bin}-runner-http" "${bin}-runner-node"
compile_app compiler ./fallback fallback.js
[[ $(./fallback) == 42 ]]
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
[[ $("$bin" run --node args.js -- --help -h) == '--help,-h' ]]
compile_app node ./args --node args.js
[[ $(./args --help -h) == '--help,-h' ]]
[[ $(./args 'space here' 'hé🙂' $'\xff') == 'space here,hé🙂,�' ]]
# A mismatched runtime must fail closed even when explicitly supplied.
"$bin" compile --runner "${bin}-runner-node" fallback.js -o ./mismatch
if ./mismatch > mismatch.log 2>&1; then
    echo 'A plain script ran with the Node.js runtime' >&2
    exit 1
fi
grep -q 'runtime does not support this application' mismatch.log
# Read a supplied CLI's runtime pins and run from a different executable name.
cat > tool.mjs <<'JS'
import { readFileSync } from 'node:fs';
import { basename } from 'node:path';
console.log(basename(process.argv[0]), process.argv[1], process.env.GREETING,
            readFileSync(process.argv[2], 'utf8').trim());
JS
compile_app node ./renamed --runner "$bin" --node tool.mjs
echo 'Offscript!' > 'input file'
[[ $(GREETING=Hello ./renamed 'input file') == 'renamed tool.mjs Hello Offscript!' ]]
# An actual use of the WebAssembly API still requires the compiler.
echo 'console.log(WebAssembly.validate(new Uint8Array([0,97,115,109,1,0,0,0])), process.argv[2]);' > check.js
compile_app compiler ./dynamic-node --node check.js
[[ $(./dynamic-node ok) == 'true ok' ]]
# Plain JavaScript can require shared memory support without any CLI flags.
cat > shared.js <<'JS'
const view = new Int32Array(new SharedArrayBuffer(4));
Atomics.store(view, 0, 42);
console.log(Atomics.load(view, 0));
JS
"$bin" compile shared.js -o ./shared
[[ $(./shared) == 42 ]]
rm ./alternate ./fallback ./args ./shared

# An explicitly supplied destination CLI must select the same runtime as
# the installed CLI. Read its pins without running it, as for cross-builds.
compile_app script ./supplied --runner "$bin" fallback.js
[[ $(./supplied) == 42 ]]
compile_app script ./numeric --mode native hello.ts
[[ $(./numeric) == 42 ]]
echo 'function answer() { return 42; } console.log(answer.toString())' > source.js
compile_app script ./source --embed-source source.js
rm source.js
[[ $(./source) == 'function answer() { return 42; }' ]]

# Check both source languages without the original files. The script
# host must run promise jobs before timers and respect cancellation.
cat > hello.js <<'JS'
const start = performance.now();
const canceled = setTimeout(() => console.log("unexpected timer"), 100);
clearTimeout(canceled);
let n = 0;
Promise.resolve().then(() => n++);
setTimeout(() => console.log(n === 1 && performance.now() >= start), 1);
JS
for lang in js ts; do
    if [[ $lang == ts && -n ${alias_target:-} ]]; then
        compile_app script "./hello-$lang" --standalone "hello.$lang" --target "$alias_target"
    else
        compile_app script "./hello-$lang" --standalone "hello.$lang"
    fi
    if [[ $(uname -s) == Linux ]]; then
        check_static_linux "./hello-$lang"
    fi
    rm "hello.$lang"
done
[[ $(./hello-js) == true ]]
[[ $(./hello-ts) == 42 ]]

# Scripts using Intl reuse the larger companion's locale tables.
echo 'console.log(new Intl.NumberFormat("en-US").format(1234))' > locale.js
compile_app http ./locale locale.js
[[ $(./locale) == '1,234' ]]

start_server() {
    local i
    : > server.log
    "$@" --listen 127.0.0.1:0 2> server.log &
    server_pid=$!
    for i in {1..300}; do
        url="$(sed -n 's/^Listening on \(http:[^ ]*\) .*/\1/p' server.log)"
        if [[ -n "$url" ]]; then return; fi
        kill -0 "$server_pid" || break
        sleep 0.1
    done
    cat server.log >&2
    exit 1
}

# A successful response alone can hide a missing Node runtime. Cold-start
# an auto-detected Node server in a fresh cache and reject a local rebuild
# of its shared runtime. The application's own units still compile normally.
mkdir node-app
cat > node-app/server.mjs <<'JS'
import { createServer } from 'node:http';
createServer((req, res) => res.end(req.url)).listen(0);
JS
node_cache="$smoke/node-cache"
OFFSCRIPT_CACHE_DIR="$node_cache" start_server "$bin" serve node-app/server.mjs --workers 1
[[ $(curl --noproxy '*' -fsS --max-time 5 "$url/node") == /node ]]
kill "$server_pid"
wait "$server_pid"
server_pid=
if ! compgen -G "$node_cache/runtimes/runtime-package-*.cwasm" >/dev/null ||
   compgen -G "$node_cache/runtimes/runtime-v*-script-*.cwasm" >/dev/null; then
    echo 'Node HTTP server failed to use the embedded runtime' >&2
    exit 1
fi

echo 'let n = 0; export default { fetch() { return new Response(String(++n)); } };' > server.mjs
compile_app http ./server --runtime http server.mjs
start_server ./server --workers 2 --memory-details
# New connections rotate across isolated counters on the two workers.
for expected in 1 1 2; do
    [[ $(curl --noproxy '*' -fsS --max-time 5 "$url/") == "$expected" ]]
done
curl --noproxy '*' -fsS --max-time 5 -X POST "$url/__offscript/diagnostics/trim?level=full" > trim.json
grep -q '"workers"' trim.json
kill "$server_pid"
wait "$server_pid"
server_pid=

# A different heap is baked into the same precompiled runtime.
compile_app http ./heap --runtime http --gc-heap-mib 8 server.mjs
./heap --help | grep -q '8 MiB'
start_server ./heap
[[ $(curl --noproxy '*' -fsS --max-time 5 "$url/") == 1 ]]
echo 'const response = await fetch(process.argv[2]); console.log(response.status, await response.text())' > client.mjs
compile_app node ./client --node client.mjs
[[ $(./client "$url/") == '200 2' ]]
# No Node binding survives linking in a client using only global fetch.
printf 'const r = await fetch("%s/"); console.log(r.status, await r.text());\n' "$url" > fetch-only.mjs
compile_app node ./fetch-only --node fetch-only.mjs
[[ $(./fetch-only) == '200 3' ]]
kill "$server_pid"
wait "$server_pid"
server_pid=

# A server that reaches `crypto` gets the runtime that hosts it.
cat > digest.mjs <<'JS'
export default { async fetch() {
    const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode('abc')));
    return new Response(`${hash[0].toString(16)}${hash[1].toString(16)} ${crypto.randomUUID().length}`);
} };
JS
compile_app http-crypto ./digest --runtime http digest.mjs
start_server ./digest --workers 1
[[ $(curl --noproxy '*' -fsS --max-time 5 "$url/") == 'ba78 36' ]]
kill "$server_pid"
wait "$server_pid"
server_pid=

# A transitive dependency can require a compiler even if the entry point
# appears to be a simple response.
echo 'export const ok = WebAssembly.validate(new Uint8Array([0,97,115,109,1,0,0,0]));' > check.mjs
echo 'import { ok } from "./check.mjs"; export default { fetch() { return new Response(String(ok)); } };' > dynamic.mjs
"$bin" compile --runtime http dynamic.mjs -o ./dynamic
start_server ./dynamic --workers 1
[[ $(curl --noproxy '*' -fsS --max-time 5 "$url/") == true ]]
kill "$server_pid"
wait "$server_pid"
server_pid=

# Promotion must preserve the actual module state and the active server.
OFFSCRIPT_TIER_STATS=1 start_server "$bin" serve server.mjs
for i in {1..100}; do
    [[ $(curl --noproxy '*' -fsS --max-time 5 "$url/") == "$i" ]]
    if grep -q 'offscript-tier-up-install:' server.log; then break; fi
    sleep 0.05
done
grep -q 'offscript-tier-up-install:' server.log || { cat server.log >&2; exit 1; }
[[ $(curl --noproxy '*' -fsS --max-time 5 "$url/") == "$((i + 1))" ]]
echo 'Release archive passed'
