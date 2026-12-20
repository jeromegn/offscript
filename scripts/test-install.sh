#!/bin/sh
# Exercise both installer entry points using local release fixtures only.
set -eu

installer="$(cd "$(dirname "$0")" && pwd)/install.sh"
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
trap 'exit 1' HUP INT TERM
cd "$root"
unset OFFSCRIPT_INSTALL_DIR OFFSCRIPT_VERSION OFFSCRIPT_OFFLINE
export HOME="$root/home" TMPDIR="$root/tmp" PATH="$root/bin:$PATH"
mkdir bin tmp releases
export system=Linux arch=x86_64
target=x86_64-unknown-linux-musl
dest="$HOME/.local/bin/offscript"
log="$root/install.log"

fail() { cat "$log" >&2; echo "$*" >&2; exit 1; }
check_log() { grep -Fq -- "$1" "$log" || fail "missing message '$1'"; }

cat > bin/uname <<'SH'
#!/bin/sh
case "$1" in
    -s) echo "$system" ;;
    -m) echo "$arch" ;;
    *) exit 1 ;;
esac
SH
cat > bin/curl <<'SH'
#!/bin/sh
set -eu
while [ "$#" -gt 0 ]; do
    case "$1" in
        -o|-O) shift; out=$1 ;;
        https://*) url=$1 ;;
    esac
    shift
done
echo "$url" >> requests
base=https://github.com/jeromegn/offscript/releases
case "$url" in
    "$base/latest") [ -z "${use_api:-}" ] && echo "$base/tag/v1.2.3" ;;
    https://api.github.com/repos/jeromegn/offscript/releases/latest)
        [ "${use_api:-}" = 1 ] && echo '{"tag_name":"v1.2.3"}' > "$out" ;;
    "$base/download/"*) cp "releases/${url#"$base/download/"}" "$out" ;;
    *) exit 1 ;;
esac
SH
chmod +x bin/uname bin/curl
ln -s curl bin/wget

fixture() { # tag version [--version exit status] [reported target]
    name=offscript-$1-$target
    archive=releases/$1/$name.tar.gz
    mkdir -p "releases/$1" "$name"
    # The fixture checks its own arguments when the installer runs it.
    # shellcheck disable=SC2016
    printf '%s\n' '#!/bin/sh' '[ "$1" = --version ] || exit 1' \
        "echo 'offscript $2 (revision test; ${4:-$target}; fixture)'" "exit ${3:-0}" > "$name/offscript"
    tar -czf "$archive" "$name/offscript"
    if command -v sha256sum >/dev/null; then
        sha256sum "$archive" > "$archive.sha256"
    else
        shasum -a 256 "$archive" > "$archive.sha256"
    fi
}

reject() {
    reason=$1
    shift
    if sh "$installer" "$@" > "$log" 2>&1; then fail "expected failure: $reason"; fi
    check_log "$reason"
    cmp "$dest" original || fail "overwrote the previous installation"
    [ -z "$(find "$TMPDIR" "$HOME" -name '.offscript.*' -print)" ] || fail "left a staged executable"
}

# Piped installer, latest release, automatic PATH hint and idempotent reinstall.
fixture v1.2.3 1.2.3
sh -s < "$installer" > "$log" 2>&1 || fail "latest"
check_log 'export PATH='
[ "$("$dest" --version)" = "offscript 1.2.3 (revision test; $target; fixture)" ]
PATH="$HOME/.local/bin:$PATH" use_api=1 sh "$installer" > "$log" 2>&1 || fail "API fallback"
check_log 'already installed'
if grep -q 'export PATH=' "$log"; then fail "unnecessary PATH hint"; fi
grep -q '/repos/jeromegn/offscript/releases/latest' requests

# A pin fetches only its matching checksum and archive. Embedded upgrades use sh -c.
fixture v2.0.0-rc.1 2.0.0-rc.1
: > requests
OFFSCRIPT_VERSION=2.0.0-rc.1 sh -c "$(cat "$installer")" offscript-install > "$log" 2>&1 || fail "pinned"
[ "$(wc -l < requests)" -eq 2 ]
[ "$("$dest" --version)" = "offscript 2.0.0-rc.1 (revision test; $target; fixture)" ]
cp "$dest" original

# Linux ARM64 uses a static package too. Apple Silicon keeps its own target.
target=aarch64-unknown-linux-musl fixture v1.2.3 1.2.3
OFFSCRIPT_INSTALL_DIR="$root/arm" arch=arm64 sh "$installer" > "$log" 2>&1 || fail "Linux arm64"
check_log 'aarch64-unknown-linux-musl'
target=aarch64-apple-darwin fixture v1.2.3 1.2.3
OFFSCRIPT_INSTALL_DIR="$root/arm" system=Darwin arch=arm64 sh "$installer" > "$log" 2>&1 || fail "macOS arm64"
check_log 'aarch64-apple-darwin'

# Offline installs support local dev archives and custom locations.
fixture dev-abc123 0.1.0
: > requests
custom="$root/another install"
OFFSCRIPT_INSTALL_DIR="$custom" OFFSCRIPT_OFFLINE=1 sh -s -- --from "$archive" \
    < "$installer" > "$log" 2>&1 || fail "offline"
[ "$("$custom/offscript" --version)" = "offscript 0.1.0 (revision test; $target; fixture)" ]
OFFSCRIPT_OFFLINE=1 reject 'OFFSCRIPT_OFFLINE=1'
OFFSCRIPT_VERSION=../bad reject 'invalid OFFSCRIPT_VERSION'
arch=riscv64 reject 'unsupported platform'
arch=arm64 reject 'aarch64-unknown-linux-musl' --from "$archive"
system=Darwin arch=arm64 reject 'aarch64-apple-darwin' --from "$archive"
# A locally selected older GNU archive is allowed for the same CPU only.
target=x86_64-unknown-linux-gnu fixture dev-legacy 0.1.0
OFFSCRIPT_INSTALL_DIR="$custom" sh "$installer" --from "$archive" > "$log" 2>&1 || fail "legacy GNU"
check_log 'x86_64-unknown-linux-gnu'
arch=arm64 reject 'aarch64-unknown-linux-gnu' --from "$archive"
target=x86_64-unknown-linux-gnu fixture dev-legacy 0.1.0 1
reject 'Use the static x86_64-unknown-linux-musl archive' --from "$archive"
[ ! -s requests ] || fail "unexpected download"

# Every failure must leave the previous binary and its version intact.
use_api=unavailable reject 'cannot find a stable release'
OFFSCRIPT_VERSION=v4.0.0 reject 'cannot download checksum'
fixture v1.0.0 1.0.0 0 x86_64-unknown-linux-gnu
reject "expected $target" --from "$archive"
fixture v1.0.0 1.0.1
reject 'expected v1.0.0' --from "$archive"
fixture v1.0.0 1.0.0 1
reject 'cannot run' --from "$archive"
fixture v1.0.0 1.0.0
printf 'damaged' >> "$archive"
reject 'checksum mismatch' --from "$archive"
rm "$archive.sha256"
reject 'missing checksum' --from "$archive"
[ -z "$(ls -A "$TMPDIR")" ] || fail "left a download directory"
echo "Offscript installer checks passed"
