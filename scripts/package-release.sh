#!/usr/bin/env bash
# Package and exercise a native build, without publishing or creating a tag.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
case "$(uname -s)/$(uname -m)" in
    Linux/x86_64) target=x86_64-unknown-linux-musl ;;
    Linux/aarch64|Linux/arm64) target=aarch64-unknown-linux-musl ;;
    Darwin/arm64|Darwin/aarch64) target=aarch64-apple-darwin ;;
    *) echo 'Use x86-64 or ARM64 Linux, or Apple silicon macOS.' >&2; exit 1 ;;
esac
version=$(sed -n 's/^version = "\([^"]*\)"$/\1/p' Cargo.toml)
revision=${OFFSCRIPT_BUILD_REVISION:-$(git rev-parse --verify HEAD)}
export OFFSCRIPT_BUILD_REVISION="$revision"
label=${1:-v$version}
if [[ "$label" != "v$version" && "$label" != "dev-${revision:0:12}" ]]; then
    echo "Expected v$version or dev-${revision:0:12}" >&2
    exit 1
fi
binary=target/release/offscript
reported=$("$binary" --version)
if [[ "$reported" != "offscript $version (revision $revision; $target; "* ]]; then
    echo "Expected Offscript $version at $revision for $target. Got $reported" >&2
    exit 1
fi
name="offscript-$label-$target"
dist=${OFFSCRIPT_DIST_DIR:-target/dist}
mkdir -p "$dist"
work=$(mktemp -d "$dist/.package.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir "$work/$name"
install -m 0755 "$binary" "$work/$name/offscript"
for runner in offscript-runner-script offscript-runner-http offscript-runner-node; do
    install -m 0644 "target/release/$runner" "$work/$name/$runner"
done
cp README.md LICENSE-MIT LICENSE-APACHE LICENSE-musl NOTICE "$work/$name/"
# Dereference the installer symlink on every platform.
install -m 0755 site/install.sh "$dist/install.sh"
archive="$name.tar.gz"
COPYFILE_DISABLE=1 tar -czf "$dist/$archive" -C "$work" "$name"
(
    cd "$dist"
    if command -v sha256sum >/dev/null; then
        sha256sum "$archive"
    else
        shasum -a 256 "$archive"
    fi > "$archive.sha256"
    cat "$archive.sha256"
)
./scripts/test-release.sh "$dist/$archive"
echo "Tested $dist/$archive"
