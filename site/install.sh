#!/bin/sh
# Install the latest release or a local archive with its adjacent .sha256 file.
#   curl -fsSL https://offscript.run/install.sh | sh
#   sh install.sh --from ./offscript-VERSION-TARGET.tar.gz
#
# OFFSCRIPT_VERSION selects a release tag, e.g. v0.1.0.
# OFFSCRIPT_INSTALL_DIR defaults to $HOME/.local/bin.
# Also embedded in the CLI for "offscript upgrade".
set -eu

repo=jeromegn/offscript
releases=https://github.com/$repo/releases
usage='usage: install.sh [--from ARCHIVE.tar.gz]'

say() { printf 'offscript-install: %s\n' "$*" >&2; }
fail() { say "error: $*"; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }

download() { # URL DEST
    if have curl; then
        curl -q --proto '=https' --tlsv1.2 --connect-timeout 15 --max-time 600 \
            -fsSL -o "$2" "$1"
    else
        wget -q --https-only -T 30 -t 2 -O "$2" "$1"
    fi
}

latest_version() {
    # Prefer the redirect over the rate-limited API. Resolve once so both
    # downloads refer to the same tag even if a release lands between them.
    if have curl; then
        url=$(curl -q --proto '=https' --tlsv1.2 --max-time 30 -fsLI \
            -o /dev/null -w '%{url_effective}' "$releases/latest") || url=""
        case "$url" in
            "$releases/tag/"*) printf '%s\n' "${url##*/}"; return ;;
        esac
    fi
    if download "https://api.github.com/repos/$repo/releases/latest" "$tmp/latest.json"; then
        sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$tmp/latest.json" | head -n 1
    fi
}

cleanup() {
    if [ -n "$staged" ]; then rm -rf "$staged"; fi
    if [ -n "$tmp" ]; then rm -rf "$tmp"; fi
}

install_offscript() {
    case "$#:${1:-}" in
        0:|2:--from) ;;
        1:--help|1:-h)
            say "$usage"
            say "Set OFFSCRIPT_VERSION to pin a release tag and OFFSCRIPT_INSTALL_DIR to change the destination."
            return
            ;;
        *) fail "$usage" ;;
    esac
    os=$(uname -s)
    arch=$(uname -m)
    case "$os/$arch" in
        Linux/x86_64|Linux/amd64) target=x86_64-unknown-linux-musl ;;
        Linux/aarch64|Linux/arm64) target=aarch64-unknown-linux-musl ;;
        Darwin/arm64|Darwin/aarch64) target=aarch64-apple-darwin ;;
        Darwin/x86_64) fail "macOS builds require Apple Silicon. If using Rosetta, retry in a native arm64 terminal." ;;
        *) fail "unsupported platform $os/$arch. Choose Linux x86_64 or arm64, or Apple Silicon macOS." ;;
    esac

    install_dir="${OFFSCRIPT_INSTALL_DIR:-}"
    if [ -z "$install_dir" ]; then
        [ -n "${HOME:-}" ] || fail "set HOME or OFFSCRIPT_INSTALL_DIR"
        install_dir="$HOME/.local/bin"
    fi
    case "$install_dir" in /*) ;; *) install_dir="$PWD/$install_dir" ;; esac
    dest="$install_dir/offscript"
    [ ! -d "$dest" ] || fail "$dest is a directory. Choose another OFFSCRIPT_INSTALL_DIR."
    have tar || fail "install tar to extract the archive"
    if have sha256sum; then
        hash=sha256sum
    elif have shasum; then
        hash='shasum -a 256'
    else
        fail "install sha256sum or shasum to verify the archive"
    fi

    tmp=
    staged=
    trap cleanup EXIT
    trap 'exit 1' HUP INT TERM
    if [ "$#" -eq 2 ]; then
        archive=$2
        case "$archive" in /*) ;; *) archive="$PWD/$archive" ;; esac
        file=${archive##*/}
        # Linux downloads are always static. An explicitly selected local
        # archive may also be an older GNU build for this CPU.
        case "$os/$file" in
            Linux/*-unknown-linux-gnu.tar.gz) target=${target%-musl}-gnu ;;
        esac
        case "$file" in
            offscript-?*-"$target".tar.gz) name=${file%.tar.gz} ;;
            *) fail "expected offscript-VERSION-$target.tar.gz for this machine" ;;
        esac
        version=${name#offscript-}
        version=${version%-"$target"}
        [ -f "$archive" ] || fail "missing archive $archive"
        [ -f "$archive.sha256" ] || fail "missing checksum $archive.sha256"
    else
        [ "${OFFSCRIPT_OFFLINE:-}" != 1 ] || fail "OFFSCRIPT_OFFLINE=1. Use --from ARCHIVE.tar.gz."
        # BusyBox wget lacks --https-only. Keep pinned and latest downloads
        # on HTTPS, including redirects, and leave offline installs independent.
        if ! have curl && ! wget --https-only --help >/dev/null 2>&1; then
            fail "install curl or GNU Wget to download a release, or use --from ARCHIVE.tar.gz"
        fi
        tmp=$(mktemp -d)
        version=${OFFSCRIPT_VERSION:-}
        [ -n "$version" ] || version=$(latest_version)
        [ -n "$version" ] || fail "cannot find a stable release at $releases. Set OFFSCRIPT_VERSION to a published tag or use --from ARCHIVE.tar.gz."
        version=v${version#v}
        case "$version" in
            *[!a-zA-Z0-9.-]*) fail "invalid OFFSCRIPT_VERSION. Use a release tag such as v0.1.0." ;;
        esac
        printf '%s\n' "$version" | grep -Eq '^v[0-9]+\.[0-9]+\.[0-9]+(-[a-zA-Z0-9.-]+)?$' \
            || fail "invalid OFFSCRIPT_VERSION. Use a release tag such as v0.1.0."
        name="offscript-$version-$target"
        archive="$tmp/$name.tar.gz"
        url="$releases/download/$version/$name.tar.gz"
        say "downloading $name"
        download "$url.sha256" "$archive.sha256" || fail "cannot download checksum $url.sha256. Check the release tag and platform at $releases."
        download "$url" "$archive" || fail "cannot download $url. Check the release tag and platform at $releases."
    fi

    expected=$(awk '{print $1; exit}' "$archive.sha256")
    actual=$($hash < "$archive") || fail "cannot calculate SHA-256 for $archive"
    [ -n "$expected" ] && [ "$expected" = "${actual%% *}" ] \
        || fail "checksum mismatch for $name.tar.gz. Download the archive and matching .sha256 file again."

    # Older releases contain the CLI alone or fewer runtimes. Stage the set on the
    # destination filesystem and check every file before replacing any of it.
    mkdir -p "$install_dir" || fail "cannot create $install_dir. Choose a writable OFFSCRIPT_INSTALL_DIR."
    staged=$(mktemp -d "$install_dir/.offscript.XXXXXXXX") || fail "cannot write to $install_dir"
    tar -tzf "$archive" > "$staged/members" || fail "cannot list $archive"
    set -- "$name/offscript"
    kinds=
    for kind in script http http-crypto node; do
        runner="offscript-runner-$kind"
        if grep -Fxq "$name/$runner" "$staged/members"; then
            [ ! -d "$install_dir/$runner" ] || fail "$install_dir/$runner is a directory"
            set -- "$@" "$name/$runner"
            kinds="$kinds $kind"
        fi
    done
    case "$kinds" in
        ''|' script http'|' script http node'|' script http http-crypto node') ;;
        *) fail "incomplete runtime files in $archive" ;;
    esac
    # -o keeps the installing user's ownership even when installing as root.
    tar -xozf "$archive" -C "$staged" "$@" || fail "cannot extract $name"
    for member do
        [ -f "$staged/$member" ] && [ ! -L "$staged/$member" ] && [ -s "$staged/$member" ] \
            || fail "expected a regular file at $member"
    done
    binary="$staged/$name/offscript"
    chmod 0755 "$binary"
    if ! build=$("$binary" --version </dev/null); then
        case "$target" in
            *-linux-gnu) fail "cannot run this GNU build. Use the static ${target%-gnu}-musl archive." ;;
            *) fail "cannot run $name on this machine. Check that the destination permits execution." ;;
        esac
    fi
    case "$build" in
        'offscript '?*) ;;
        *) fail "$name did not report an Offscript version" ;;
    esac
    # Older local archives can predate the target field in --version.
    case "$build" in
        *"; $target; "*) ;;
        *"(revision "*|*"(runtime build "*) fail "expected $target, got $build" ;;
    esac
    case "$version" in
        v[0-9]*|[0-9]*)
            reported=${build#offscript }
            [ "${reported%% *}" = "${version#v}" ] || fail "expected $version, got $build"
            ;;
    esac

    # Restore missing companions even when reinstalling the same CLI. Each CLI
    # checks its runner hashes, so an interrupted update can use the full CLI.
    shift
    for member do
        chmod 0644 "$staged/$member"
        mv -f "$staged/$member" "$install_dir/${member##*/}"
    done
    if [ -x "$dest" ] && cmp -s "$binary" "$dest"; then
        say "$build is already installed at $dest"
    else
        mv -f "$binary" "$dest"
        say "installed $build to $dest"
    fi

    active=$(command -v offscript || true)
    if [ -z "$active" ] || ! [ "$active" -ef "$dest" ]; then
        if [ -n "$active" ]; then say "your PATH currently selects $active"; fi
        say "to use this installation, add the following to your shell profile and run it now"
        quoted=$(printf '%s' "$install_dir" | sed "s/'/'\\\\''/g")
        printf '%s\n' "  export PATH='$quoted':\"\$PATH\"" >&2
    fi
    say "try offscript repl or offscript run app.ts"
}

# Wait for the entire script before modifying anything when piped to sh.
install_offscript "$@"
