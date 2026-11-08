# Precompiled runtime distributions

Ferroscript can load a packaged runtime without compiling it on the user's
machine. This is optional: missing, unsafe, stale or incompatible packages fall
back to the ordinary private cache and compilation. Without a package, runtime
and source compilation settings are unchanged.

## Produce and install

Build the CLI, then run:

```sh
ferroscript precompile --out /absolute/staging/ferroscript-runtimes --config cli
ferroscript precompile --out /absolute/staging/ferroscript-runtimes --config bowser
```

`--config cli` matches ordinary CLI runs (4 MiB initial heap, fuel disabled).
Heap/fuel overrides need their own variants through the library API. The prepare
probe's `PROBE_CONFIG=cli` instead uses an 8 MiB heap; package that exact config
through the API if needed.

Each invocation adds its engine configuration to the package index. Run packaging
invocations sequentially. The default CPU target is `baseline`: x86-64-v2 on
x86_64 and base AArch64 on aarch64. `--target x86-64-v3` requires that deployment
CPU level; `--target native` explicitly opts into build-host features. Other
architectures currently require `native`. These select Wasmtime's target triple
and Cranelift ISA flags, disabling host feature inference for baseline targets.
They do not cross-compile to another architecture or operating system.

Install the directory beside the executable as `ferroscript-runtimes`, or set
`FERROSCRIPT_PRECOMPILED_DIR` to its absolute path. The library's
`set_precompiled_runtime_dir(path)` takes precedence; call it once, before any
runtime preparation or worker starts. The selected directory/index is fixed for
the process lifetime. Replacing a distribution takes effect in new processes.

The package includes runtime Wasm and linkage metadata, native runtime code,
fixed tier-0 entry templates (primary and quick compiler), the CLI page shell,
and all optional engines: RegExp, normalization, Temporal and Intl. User script
compilation still happens as needed. Source-specific scripts are never included.
A package can contain up to 128 native keys and eight engine/CPU variants per key.

## Bowser packaging with its own Engine

`--config bowser` reproduces `examples/tier0_prepare.rs`'s `PROBE_CONFIG=bowser`.
For integration, use the exact configuration with which Bowser creates its
Engine, including collector, fuel, epoch interruption, stack sizes, inlining,
quick compiler settings and host-entry policy:

```rust
let mut config = bowser_engine_config(); // the embedder's own settings
ferroscript::configure_precompile_target(
    &mut config, ferroscript::PrecompileTarget::Baseline,
)?;
let engine = wasmtime::Engine::new(&config).map_err(|e| anyhow::anyhow!("{e:#}"))?;
ferroscript::precompile_runtimes(
    &engine, staging_dir,
    &[ferroscript::RuntimeTarget::default()],
)?;
```

Use `RuntimeTarget { variant, options }` for additional runtime variants or
JavaScript options. The default is the ordinary Script runtime. Browser variants
also bind their page bridge's binding key. Generate the package with the same
Ferroscript library sources and dependency lockfile as the shipped application.
For consumer preparation, prefer `units::runtime_preparation` and its `module`
method: metadata remains mapped without constructing the independent mutable
`Runtime.wasm` Vec required by the older public `units::runtime` API.

The consumer can keep its normal native Engine: a baseline artifact is accepted
when Wasmtime determines that its CPU and configuration requirements are met.

## Trust, mapping and invalidation

A `.cwasm` file contains native machine code. Every directory component is opened
without following symlinks and must belong to root or the effective user, without
group/world write permission. Files are opened with `O_NOFOLLOW`, checked through
the resulting descriptor, must be regular files with the same ownership rule,
and must not be group/world writable. A 0755 directory with 0644 root-owned files
is suitable for system packaging. Unsafe paths/files are ignored with one warning.
Relative paths, `..` components and paths through symbolic links are rejected.

The consumer never writes, touches timestamps, copies or evicts files in this
directory. Native code maps directly from the verified read-only file descriptor;
metadata text and the runtime image also stay file-backed. Publishers must replace
complete files by rename, never modify or truncate a published inode. The producer
writes complete temporary files, renames them, and publishes the index last.

Artifact names include a portable source build identity, runtime ID and/or Wasm
content identity, and the engine's compatibility hash. The build identity hashes
source files under `src`, `crates` and `vendor`, plus build.rs, Cargo.toml and
Cargo.lock, the target triple and semantic Cargo features; it excludes the executable path, inode and installation location.
It intentionally invalidates packages conservatively after source changes.
The existing user-cache names and retirement rules are unchanged.

Because the engine hash includes CPU features, a bounded index supplies candidates
for the same logical runtime key. Wasmtime checks version, ABI, target CPU and
configuration before use. Rejection silently proceeds to another candidate, the
private cache or compilation. Set `FERROSCRIPT_PRECOMPILED_DIAGNOSTICS=1` for one
compatibility diagnostic. A valid package's index is read once per process;
modules retain mappings only for their ordinary lifetimes.

## Optional single-file build

The `embed-precompiled-runtimes` feature embeds the default CLI/baseline package.
A Cargo build script cannot link its own library, so this uses two explicit stages:

```sh
scripts/agent-cargo.sh build --bin ferroscript
cp target/test262/ferroscript target/precompile-bootstrap
FERROSCRIPT_PRECOMPILE_BIN="$PWD/target/precompile-bootstrap" \
  scripts/agent-cargo.sh build --bin ferroscript --features embed-precompiled-runtimes
```

`build.rs` runs that bootstrap producer into OUT_DIR and includes the artifacts in
the binary. It rejects a bootstrap from different sources or semantic features. The runtime selects a
verified external directory first, then embedded artifacts, then its private
cache/compilation. An embedded package still undergoes Wasmtime compatibility
checks, so a custom Bowser configuration falls back normally.

Embedded native code is copied by Wasmtime to executable anonymous mappings;
external distributions share file-backed mappings across processes. Embedded
metadata currently uses owned decoding. In the same-profile measurement it added
17.65 MiB to the binary and about 23 MiB RSS/24 MiB private memory versus the
external directory (37 ms external versus 47 ms embedded startup). Prefer the directory for browser fleets;
the single-file option trades binary size and private memory for packaging ease.

## Validation and measurements

Focused unit tests cover the complete producer/load round trip for CLI and Bowser
configs, baseline-to-native compatibility, all optional engines and fixed entries,
and rejected headers/configs, writable directories/files and symlinks. Integration
checks use fresh caches so a successful load cannot be a user-cache hit.

Measurement results are recorded in `docs/precompiled.md`. Peak private memory
there is sampled from `/proc/PID/smaps_rollup`, so it is a lower bound, separate
from process peak RSS. Cold runs include runtime preparation and execution of a
small script exercising every optional engine. Warm preparation measurements
exclude fixed runtime compilation as in the main performance probes.
