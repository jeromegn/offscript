# Startup ELF layout for Linux embedders

Ferroscript ships an optional linker placement script at `link/host-startup.ld`.
It groups host functions observed during startup and preparation, reducing the
number of executable file pages touched by a cold process. This changes code
placement only: unmatched sections retain their ordinary order, and no code is
removed. It does not change engine warming, runtime caches or guest memory.

The optimized x86-64 Linux CLI already uses it. Link arguments emitted by a
Rust dependency's build script do **not** propagate to an embedding executable.
Bowser and other embedders must explicitly adopt the script at their final link.
For example, in the embedding application's `.cargo/config.toml`:

```toml
[target.x86_64-unknown-linux-gnu]
rustflags = ["-C", "link-arg=-T/absolute/path/to/ferroscript/link/host-startup.ld"]
```

Replace the absolute path with the checked-out crate's script. Alternatively,
emit the same `cargo:rustc-link-arg=-T...` from the application's build script.
Use a GNU-compatible ELF linker (GNU ld or lld), optimized per-function code
sections and the same layout for control/candidate comparisons. Thin LTO is
supported. Other platforms and linkers should keep their ordinary layout.

Within the Ferroscript package, `FERROSCRIPT_HOST_STARTUP_LAYOUT=all` opts all
package targets, including the embedding examples, into that same final-link
argument. The unset/default setting continues to apply it only to the CLI;
`FERROSCRIPT_HOST_STARTUP_LAYOUT=0` disables it. The `all` setting is a local
package build convenience, **not** an argument exported to downstream crates.
The `OPT_LEVEL=3`, Linux and x86-64 guards still apply.

## Packed relocations

Optimized x86-64 Linux package executables, including the CLI and examples,
use packed relative relocations by default. The loader processes compact
bitmaps instead of an individual ELF record for every relocated pointer.
The relocated pointers and their writable pages remain. Embedders such as
Bowser must add this pair to their application's `rustflags` array:

```toml
"-C", "link-arg=-Wl,-z,pack-relative-relocs"
```

Within this package, `FERROSCRIPT_ELF_RELR=0` disables packing for deployment
to older loaders; `1` retains its previous meaning. Packing is independent
of the placement setting and does not propagate to dependents. The existing
Linux, x86-64 and `OPT_LEVEL=3` guards apply, so development/test262 builds
keep their ordinary link configuration. Use a GNU-compatible linker that
supports `-z pack-relative-relocs` and a loader that supports `DT_RELR`
(glibc 2.36 or newer). Set the opt-out when building; it cannot change an
already linked executable. Inspect
the final executable with `readelf -d` and `readelf -WS`; a compatible build
has a `RELR` dynamic tag and a `.relr.dyn` section. This option does not change
Ferroscript's Wasm artifacts or runtime cache format.

The hints use wildcard compiler hashes. Changed compiler versions and generic
instantiations can miss hints without affecting correctness. To regenerate,
record startup/preparation with `perf record -e instructions:u -c 10000 -d`,
then use `bench/tier0/host-text-profile.py` with the exact recorded executable
and `--existing link/host-startup.ld`. Check both startup and large-script
preparation after changing placement; section size is not resident memory.

Embedding probe measurements with these options assume that Bowser adopts the
corresponding final-link flags above. See `docs/mem-retained.md` for the current
floor measurements and remaining costs. These flags do not automatically change
an embedding application's final link.
