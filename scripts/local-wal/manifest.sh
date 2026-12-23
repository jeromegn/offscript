#!/bin/sh
# Cargo resolves every optional Git dependency, even on unrelated targets.
# Keep the private Greff prototype opt-in without forking the CLI sources.
set -eu
cd "$(dirname "$0")/../.."
out="$PWD/target/local-wal"
mkdir -p "$out"
for entry in bench build.rs crates examples link scripts src tests vendor; do
    if [ ! -L "$out/$entry" ]; then
        ln -sT "../../$entry" "$out/$entry" || test -L "$out/$entry"
    fi
done

# Keep the paths stable for Cargo's incremental cache. Publish complete
# files only, including when two developers request the manifest at once.
tmp=$(mktemp -d "$out/.prepare.XXXXXXXX")
trap 'rm -rf "$tmp"' EXIT
sed -e '/^\[target.*target_arch = "x86_64".*\.dependencies\]$/r scripts/local-wal/dependencies.toml' \
    -e '/^\[features\]$/r scripts/local-wal/feature.toml' Cargo.toml > "$tmp/Cargo.toml"
grep -q '^greff-wal = ' "$tmp/Cargo.toml"
grep -q '^unikernel-local-wal = ' "$tmp/Cargo.toml"
cp scripts/local-wal/Cargo.lock "$tmp/Cargo.lock"
for file in Cargo.toml Cargo.lock; do
    if ! cmp -s "$tmp/$file" "$out/$file"; then
        mv "$tmp/$file" "$out/$file"
    fi
done
printf '%s\n' "$out/Cargo.toml"
