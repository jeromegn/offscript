#!/usr/bin/env bash
# Print the directory of QuickJS-NG 0.16.2's C sources for the benchmark and
# differential tooling, extracting them on first use.
#
# The sources come unmodified from the crates.io rquickjs-sys 0.14.0 package
# (it bundles QuickJS-NG under quickjs/). The archive is taken from Cargo's
# registry cache when present, otherwise downloaded, and always checked against
# the pinned SHA-256 before extraction into target/tools/.
set -euo pipefail
root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
package=rquickjs-sys-0.14.0
sha256=cee271d0eeba64f0915b846cb7ae02e16faf3dfdffdca91731101d9d30fe3423
dest="$root/target/tools/$package"
if [[ ! -f "$dest/.complete" ]]; then
    archive="$(ls "${CARGO_HOME:-$HOME/.cargo}"/registry/cache/*/"$package.crate" 2>/dev/null | head -1 || true)"
    scratch="$(mktemp -d)"
    trap 'rm -rf "$scratch"' EXIT
    if [[ -z "$archive" ]]; then
        archive="$scratch/$package.crate"
        curl -fsSL -o "$archive" "https://static.crates.io/crates/rquickjs-sys/$package.crate"
    fi
    echo "$sha256  $archive" | sha256sum -c --quiet - >&2
    tar -xzf "$archive" -C "$scratch"
    rm -rf "$dest"
    mkdir -p "$(dirname -- "$dest")"
    mv "$scratch/$package" "$dest"
    touch "$dest/.complete"
fi
echo "$dest/quickjs"
