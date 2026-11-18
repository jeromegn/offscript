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

`--config cli` matches ordinary CLI runs (16 MiB initial heap, fuel disabled).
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

## Precompile on first launch

Bowser can warm its **normal private user cache** in a background thread. Use the
same Engine instance/configuration as page loads:

```rust
let engine = wasmtime::Engine::new(
    &ferroscript::engine_profile(ferroscript::Profile::Browser),
).map_err(|e| anyhow::anyhow!("{e:#}"))?;
let targets = [ferroscript::RuntimeTarget::default()];
if !ferroscript::runtime::is_precompiled(&engine, &targets) {
    let background_engine = engine.clone();
    std::thread::spawn(move || {
        match ferroscript::runtime::precompile(&background_engine, &targets) {
            Ok(report) => eprintln!("runtime warm-up: {report:?}"),
            Err(error) => eprintln!("runtime warm-up unavailable: {error:#}"),
        }
    });
}
// Open pages normally with `engine`; no warm-up join is required.
```

`precompile` fills runtime Wasm/metadata, native runtime, full/quick tier-0 entry
templates, the Script shell and all optional engines. The report lists compiled,
skipped and restored artifacts (trusted package imports avoid compilation).
It works one artifact at a time, using the same runtime, shell, entry and optional
engine publication locks as page loads. Concurrent warm-up calls are serialized.
A page waits for an in-progress compile and maps the published result. These locks
coordinate threads in this process; independent processes can still compile the
same miss. Set Wasmtime's compilation parallelism on the Engine to control its
compiler threads; there is no extra warm-up worker pool.

A bounded readiness receipt binds the executable/build, engine compatibility hash,
quick compiler settings, ordered targets, runtime build identity and JS options.
A ready call reads this small receipt and opens/checks the listed artifacts:
no Module deserialization, runtime metadata decoding or compiler worker. When an ordinary page load seeded the cache before any receipt existed, a bounded
directory scan and a hash of the small entry template discover the same artifacts
without deserialization. Normal cache eviction invalidates readiness. `is_precompiled` is an existence/security
hint, not content validation; ordinary loads still reject corrupt native files
and compile a replacement. Missing/unwritable private caches return an error from
`precompile`; page loading keeps its existing fallback. Receipts share FileStore's
48-file bound; large target sets can exceed it and return an error.

## Optional single-file build

`embed-precompiled-runtimes` embeds individually zstd-compressed artifacts at
level 19. The default profiles are **cli,bowser**, with the conservative baseline
CPU target. Produce the bootstrap CLI and final CLI in one command:

```sh
scripts/build-embedded.sh
# Or include only one profile:
FERROSCRIPT_PRECOMPILE_CONFIGS=bowser scripts/build-embedded.sh
```

Set `FERROSCRIPT_PRECOMPILE_TARGET=native` for an exact-CPU deployment.
The package carries one full Intl guest. Its native artifact requires an
exact engine and ISA match, even when
other parts of a conservative-baseline package can load. See the measured
sizes and fallback behavior in [intl-cold.md](intl-cold.md).

The script uses the required agent build wrapper. `FERROSCRIPT_BUILD_FEATURES`
adds the same comma-separated semantic features to both builds. `build.rs` invokes
the bootstrap's packaging API, checks its source/feature identity and generates
compressed include files in OUT_DIR. A stale bootstrap fails the build.

For a downstream Bowser Cargo build, enable this dependency feature:

```toml
ferroscript = { path = "../ferroscript", features = ["embed-precompiled-runtimes"] }
```

First build the exact-source Ferroscript bootstrap CLI without embedding (the
script keeps it in `target/embedded-bootstrap/ferroscript`). Then set these
variables in Bowser's normal build environment:

```sh
export FERROSCRIPT_PRECOMPILE_BIN=/absolute/ferroscript/target/embedded-bootstrap/ferroscript
export FERROSCRIPT_PRECOMPILE_CONFIGS=bowser
# Run Bowser's normal Cargo build here.
```

Match bootstrap semantic features to the features enabled by the downstream
crate. Use `engine_profile(Profile::Browser)` when creating Bowser's Engine to
match the embedded Bowser preset. Custom configurations can instead use the
packaging API and an external distribution. Serialized custom config files are
not implemented. A mismatched engine/config still falls back to compilation.

Lookup checks a trusted external directory first. Embedded native artifacts are
**never executed from embedded bytes when the private cache is writable**. On
first use, each needed artifact streams into an atomic private-cache publication;
then it maps from that file. Later processes use the same shared file-backed
path with no decompression. Tiny compatibility probes avoid decompressing large
artifacts for the wrong embedded configuration. Extraction is serialized to bound
decoder memory and share publication among concurrent threads. Optional engines
remain compressed until requested. Wasm/manifest files also extract and map.
The embedded index and compatibility matches have bounded process lifetimes;
there are no new retained Engine/Module roots.

When no private cache is writable, one diagnostic explains the in-memory decode
fallback. Only that fallback deserializes temporary owned native bytes. Embedding
is opt-in; without the feature, zstd is not linked and ordinary lookup behavior
is unchanged. External distributions continue mapping directly, without copies
or private-cache writes.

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

On the measured host, the Bowser-only feature added 3.69 MiB to the O2 binary;
embedding both profiles added 7.28 MiB to a matching release binary. A release
Bowser all-engine realm started in 49.1 ms with first extraction, versus 21.5 ms
from an external directory; subsequent processes measured 21.3 versus 18.6 ms.
Subsequent peak RSS was 28.7 versus 28.5 MiB. Both paths had 60 KiB of anonymous
native mappings per process in the two-process sharing check. Fresh cache files
can appear as shared dirty pages until writeback; that is file-cache memory.

With one compiler thread on a locked CPU, Bowser cold API warm-up took 4.207 s
and peaked at 258.6 MiB RSS; a ready call took 46 microseconds. A dom-shim/base.js
page opened at 500 ms waited 4.499 s with warm-up versus 4.879 s without it, while
process peak RSS increased from 276.3 to 321.2 MiB. Warm-up starts work earlier
and compiles optional engines the page may not use; shipped artifacts avoid that
cold compilation. Explicit API imports may serialize package/in-process modules
into the ordinary private namespace. Detailed conditions, private-memory samples,
CLI measurements and the remaining warm-memory gap are in the lane handoff.
