#!/bin/sh
# Install the latest Offscript release:
#
#   curl -fsSL https://raw.githubusercontent.com/jeromegn/offscript/main/scripts/install.sh | sh
#
# Environment knobs:
#   OFFSCRIPT_VERSION      Release tag to install (default: the latest release).
#   OFFSCRIPT_INSTALL_DIR  Directory for the `offscript` binary
#                          (default: $HOME/.local/bin).
#
# Supported platforms: Linux (x86_64, aarch64) and macOS (aarch64).
# Needs curl or wget, tar, and sha256sum or shasum.
set -eu

REPO="jeromegn/offscript"
BASE_URL="https://github.com/$REPO/releases"

say() { printf 'offscript-install: %s\n' "$*" >&2; }
fail() { say "error: $*"; exit 1; }

have() { command -v "$1" >/dev/null 2>&1; }

download() { # URL DEST
    if have curl; then
        curl --proto '=https' --tlsv1.2 -fsSL "$1" -o "$2"
    elif have wget; then
        wget -q --https-only -O "$2" "$1"
    else
        fail "need curl or wget"
    fi
}

latest_version() {
    # The /latest redirect names the tag without using the rate-limited API.
    if have curl; then
        url=$(curl --proto '=https' --tlsv1.2 -fsSLI -o /dev/null -w '%{url_effective}' "$BASE_URL/latest") || url=""
        case "$url" in
            */releases/tag/*) printf '%s\n' "${url##*/}"; return 0 ;;
        esac
    fi
    api="https://api.github.com/repos/$REPO/releases/latest"
    if have curl; then
        json=$(curl --proto '=https' --tlsv1.2 -fsSL "$api") || json=""
    elif have wget; then
        json=$(wget -q --https-only -O - "$api") || json=""
    else
        fail "need curl or wget"
    fi
    tag=$(printf '%s\n' "$json" | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)
    [ -n "$tag" ] || fail "could not determine the latest release; set OFFSCRIPT_VERSION"
    printf '%s\n' "$tag"
}

os=$(uname -s)
arch=$(uname -m)
case "$arch" in
    x86_64 | amd64) arch=x86_64 ;;
    aarch64 | arm64) arch=aarch64 ;;
    *) fail "unsupported architecture: $arch" ;;
esac
case "$os" in
    Linux) target="$arch-unknown-linux-gnu" ;;
    Darwin)
        [ "$arch" = aarch64 ] || fail "only Apple silicon (aarch64) macOS is supported"
        target="aarch64-apple-darwin"
        ;;
    *) fail "unsupported operating system: $os (supported: Linux, macOS)" ;;
esac

version="${OFFSCRIPT_VERSION:-}"
[ -n "$version" ] || version=$(latest_version)
name="offscript-$version-$target"
install_dir="${OFFSCRIPT_INSTALL_DIR:-$HOME/.local/bin}"

tmp=$(mktemp -d 2>/dev/null || mktemp -d -t offscript-install)
trap 'rm -rf "$tmp"' EXIT
trap 'exit 1' INT TERM

say "downloading $name"
download "$BASE_URL/download/$version/$name.tar.gz" "$tmp/$name.tar.gz" \
    || fail "download failed: $BASE_URL/download/$version/$name.tar.gz"
download "$BASE_URL/download/$version/$name.tar.gz.sha256" "$tmp/$name.tar.gz.sha256" \
    || fail "checksum download failed"

expected=$(awk '{print $1; exit}' "$tmp/$name.tar.gz.sha256")
if have sha256sum; then
    actual=$(sha256sum "$tmp/$name.tar.gz" | awk '{print $1}')
elif have shasum; then
    actual=$(shasum -a 256 "$tmp/$name.tar.gz" | awk '{print $1}')
else
    fail "need sha256sum or shasum to verify the download"
fi
[ -n "$expected" ] && [ "$expected" = "$actual" ] \
    || fail "checksum mismatch for $name.tar.gz (expected $expected, got $actual)"

tar -xzf "$tmp/$name.tar.gz" -C "$tmp"
[ -f "$tmp/$name/offscript" ] || fail "archive does not contain $name/offscript"

mkdir -p "$install_dir"
# Install through a temporary name so a running binary is replaced atomically.
cp "$tmp/$name/offscript" "$install_dir/.offscript.new"
chmod 0755 "$install_dir/.offscript.new"
mv -f "$install_dir/.offscript.new" "$install_dir/offscript"

say "installed $("$install_dir/offscript" --version 2>/dev/null || printf 'offscript %s' "$version") to $install_dir/offscript"

case ":${PATH:-}:" in
    *":$install_dir:"*) ;;
    *)
        say "$install_dir is not on your PATH; add it with:"
        say "  export PATH=\"$install_dir:\$PATH\""
        ;;
esac
