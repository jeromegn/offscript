#!/usr/bin/env bash
# Native Linux runners only. Exercise the same offline installation on
# Alpine (BusyBox, musl) and a minimal Ubuntu without a CA package.
set -euo pipefail
archive=$(realpath "$1")
alpine=alpine:3.23@sha256:469c9ea410b9215eaee7976ba6c0639039b444be8e5d638f7abbada189971eb2
ubuntu=ubuntu:22.04@sha256:f8094bc50f643efc04935a4bc01e4050c7e117cfaefc6653c8215aa876f7762f
for image in "$alpine" "$ubuntu"; do
    echo "Testing Linux release in $image"
    docker run --rm -i --network none --user 65534:65534 \
        -e HOME=/tmp -e OFFSCRIPT_OFFLINE=1 -w /tmp \
        -v "$(dirname "$archive"):/dist:ro" \
        "$image" sh -es -- "/dist/${archive##*/}" <<'CHECK'
sh /dist/install.sh --from "$1"
export PATH="$HOME/.local/bin:$PATH"
offscript upgrade --from "$1"
test "$(offscript -e 'console.log(6 * 7)')" = 42
echo 'const n: number = 42; console.log(n)' > hello.ts
offscript compile hello.ts -o ./hello
test "$(./hello)" = 42

# Use only loopback. Make a request from the script host and another
# from inside an HTTP handler. Both clients initialize their TLS policy
# even for plain HTTP, which used to fail in images without system roots.
cat > server.mjs <<'JS'
export default {
    async fetch(request) {
        if (new URL(request.url).pathname === "/origin") return new Response("OK");
        const result = await fetch("http://127.0.0.1:8799/origin");
        return new Response("proxy-" + await result.text());
    }
};
JS
offscript serve server.mjs --listen 127.0.0.1:8799 > server.log 2>&1 &
server=$!
trap 'kill "$server" 2>/dev/null || true' EXIT
i=0
until grep -q Listening server.log; do
    i=$((i+1))
    if [ "$i" -gt 300 ] || ! kill -0 "$server"; then cat server.log; exit 1; fi
    sleep .1
done
cat > client.mjs <<'JS'
const r = await fetch("http://127.0.0.1:8799/");
if (r.status !== 200 || await r.text() !== "proxy-OK") throw Error("fetch failed");
JS
timeout 30 offscript run --node client.mjs || { cat server.log; exit 1; }
# Compile on this machine, then run the executable away from the installer.
offscript compile --node client.mjs -o ./tool
timeout 30 ./tool || { cat server.log; exit 1; }
CHECK
done
