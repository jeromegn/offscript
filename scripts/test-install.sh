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

# Pass the target explicitly. Some /bin/sh versions keep assignments
# preceding a function call in the caller's environment.
fixture() { # target tag version [--version exit status] [reported target] [runner kinds]
    fixture_target=$1
    shift
    name=offscript-$1-$fixture_target
    archive=releases/$1/$name.tar.gz
    mkdir -p "releases/$1" "$name"
    # The fixture checks its own arguments when the installer runs it.
    # shellcheck disable=SC2016
    printf '%s\n' '#!/bin/sh' '[ "$1" = --version ] || exit 1' \
        "echo 'offscript $2 (revision test; ${4:-$fixture_target}; fixture)'" "exit ${3:-0}" > "$name/offscript"
    kinds=${5-'script http http-crypto node'}
    set -- "$name/offscript"
    for kind in $kinds; do
        echo "$name-$kind" > "$name/offscript-runner-$kind"
        set -- "$@" "$name/offscript-runner-$kind"
    done
    tar -czf "$archive" "$@"
    if command -v sha256sum >/dev/null; then
        sha256sum "$archive" > "$archive.sha256"
    else
        shasum -a 256 "$archive" > "$archive.sha256"
    fi
}

check_runners() { # install dir [runner kinds]
    for kind in script http http-crypto node; do
        runner="offscript-runner-$kind"
        case " ${2-script http http-crypto node} " in
            *" $kind "*) ;;
            *) [ ! -e "$1/$runner" ] || fail "unexpected $runner"; continue ;;
        esac
        cmp "$name/$runner" "$1/$runner" || fail "incorrect $runner"
        [ ! -x "$1/$runner" ] || fail "$runner should be installed as data"
    done
}

reject() {
    reason=$1
    shift
    if sh "$installer" "$@" > "$log" 2>&1; then fail "expected failure: $reason"; fi
    check_log "$reason"
    cmp "$dest" original || fail "overwrote the previous installation"
    for kind in script http http-crypto node; do
        cmp "$dest-runner-$kind" "original-$kind" || fail "overwrote the $kind runner"
    done
    [ -z "$(find "$TMPDIR" "$HOME" -name '.offscript.*' -print)" ] || fail "left a staged executable"
}

# Piped installer, latest release, automatic PATH hint and idempotent reinstall.
fixture "$target" v1.2.3 1.2.3
sh -s < "$installer" > "$log" 2>&1 || fail "latest"
check_log 'export PATH='
[ "$("$dest" --version)" = "offscript 1.2.3 (revision test; $target; fixture)" ]
check_runners "$HOME/.local/bin"
rm "$dest-runner-script"
echo broken > "$dest-runner-http"
rm "$dest-runner-http-crypto" "$dest-runner-node"
PATH="$HOME/.local/bin:$PATH" use_api=1 sh "$installer" > "$log" 2>&1 || fail "API fallback"
check_log 'already installed'
check_runners "$HOME/.local/bin"
if grep -q 'export PATH=' "$log"; then fail "unnecessary PATH hint"; fi
grep -q '/repos/jeromegn/offscript/releases/latest' requests

# A pin fetches only its matching checksum and archive. Embedded upgrades use sh -c.
fixture "$target" v2.0.0-rc.1 2.0.0-rc.1
: > requests
OFFSCRIPT_VERSION=2.0.0-rc.1 sh -c "$(cat "$installer")" offscript-install > "$log" 2>&1 || fail "pinned"
[ "$(wc -l < requests)" -eq 2 ]
[ "$("$dest" --version)" = "offscript 2.0.0-rc.1 (revision test; $target; fixture)" ]
check_runners "$HOME/.local/bin"
cp "$dest" original
for kind in script http http-crypto node; do
    cp "$dest-runner-$kind" "original-$kind"
done

# Linux ARM64 uses a static package too. Apple Silicon keeps its own target.
fixture aarch64-unknown-linux-musl v1.2.3 1.2.3
OFFSCRIPT_INSTALL_DIR="$root/arm" arch=arm64 sh "$installer" > "$log" 2>&1 || fail "Linux arm64"
check_log 'aarch64-unknown-linux-musl'
fixture aarch64-apple-darwin v1.2.3 1.2.3
OFFSCRIPT_INSTALL_DIR="$root/arm" system=Darwin arch=arm64 sh "$installer" > "$log" 2>&1 || fail "macOS arm64"
check_log 'aarch64-apple-darwin'

# Offline installs support local dev archives and custom locations.
fixture "$target" dev-abc123 0.1.0
: > requests
custom="$root/another install"
OFFSCRIPT_INSTALL_DIR="$custom" OFFSCRIPT_OFFLINE=1 sh -s -- --from "$archive" \
    < "$installer" > "$log" 2>&1 || fail "offline"
[ "$("$custom/offscript" --version)" = "offscript 0.1.0 (revision test; $target; fixture)" ]
check_runners "$custom"
( export OFFSCRIPT_OFFLINE=1; reject 'OFFSCRIPT_OFFLINE=1' )
( export OFFSCRIPT_VERSION=../bad; reject 'invalid OFFSCRIPT_VERSION' )
( export arch=riscv64; reject 'unsupported platform' )
( export arch=arm64; reject 'aarch64-unknown-linux-musl' --from "$archive" )
( export system=Darwin arch=arm64; reject 'aarch64-apple-darwin' --from "$archive" )
# v0.1.0 shipped two runtime files and v0.1.1 three.
fixture "$target" dev-pair 0.1.0 0 '' 'script http'
OFFSCRIPT_INSTALL_DIR="$root/pair" sh "$installer" --from "$archive" > "$log" 2>&1 || fail "two runtimes"
check_runners "$root/pair" 'script http'
fixture "$target" dev-three 0.1.1 0 '' 'script http node'
OFFSCRIPT_INSTALL_DIR="$root/three" sh "$installer" --from "$archive" > "$log" 2>&1 || fail "three runtimes"
check_runners "$root/three" 'script http node'
# A locally selected older GNU archive is allowed for the same CPU only.
fixture x86_64-unknown-linux-gnu dev-legacy 0.1.0 0 '' ''
OFFSCRIPT_INSTALL_DIR="$root/legacy" sh "$installer" --from "$archive" > "$log" 2>&1 || fail "legacy GNU"
check_log 'x86_64-unknown-linux-gnu'
check_runners "$root/legacy" ''
( export arch=arm64; reject 'aarch64-unknown-linux-gnu' --from "$archive" )
fixture x86_64-unknown-linux-gnu dev-legacy 0.1.0 1
reject 'Use the static x86_64-unknown-linux-musl archive' --from "$archive"
[ ! -s requests ] || fail "unexpected download"

# Every failure must leave the previous binary and its version intact.
for incomplete in script 'script node' 'http node' 'script http http-crypto' 'script http-crypto node' 'http http-crypto node'; do
    fixture "$target" v1.0.0 1.0.0 0 '' "$incomplete"
    reject 'incomplete runtime files' --from "$archive"
done
( export use_api=unavailable; reject 'cannot find a stable release' )
( export OFFSCRIPT_VERSION=v4.0.0; reject 'cannot download checksum' )
fixture "$target" v1.0.0 1.0.0 0 x86_64-unknown-linux-gnu
reject "expected $target" --from "$archive"
fixture "$target" v1.0.0 1.0.1
reject 'expected v1.0.0' --from "$archive"
fixture "$target" v1.0.0 1.0.0 1
reject 'cannot run' --from "$archive"
fixture "$target" v1.0.0 1.0.0
printf 'damaged' >> "$archive"
reject 'checksum mismatch' --from "$archive"
rm "$archive.sha256"
reject 'missing checksum' --from "$archive"
[ -z "$(ls -A "$TMPDIR")" ] || fail "left a download directory"
echo "Offscript installer checks passed"
