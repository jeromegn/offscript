# Build memory

`scripts/cargo-memory-guard.sh` runs the pinned Cargo wrapper in a Linux
systemd user scope. By default the scope is limited to 8 GiB of memory and no
swap, and Cargo uses four jobs. Set `FERROSCRIPT_CARGO_MEMORY_MAX`,
`FERROSCRIPT_CARGO_SWAP_MAX`, or `CARGO_BUILD_JOBS` to override these defaults.
The script requires a working `systemd-run --user`; it fails rather than
silently running without a limit. A build exceeding the limit can be killed.
The limit applies to one invocation and its children, so separate invocations
still need a shared concurrency budget.

For conformance development, use the debug profile and a target directory on
the larger filesystem. Run only one build group at a time, and cap test
concurrency separately, for example:

```sh
RUSTC_WRAPPER= NIX_HARDENING_ENABLE='' \
  CARGO_TARGET_DIR=/data/ferroscript-target \
  RUST_TEST_THREADS=1 scripts/cargo-memory-guard.sh test --test conformance
```

## Investigation, 2026-10-27

Two unguarded, concurrent release builds were started during conformance work.
The kernel killed rustc processes whose anonymous RSS had reached approximately
39.8 GiB and 42.8 GiB. The second compiler was using a JAWSM release target;
both targets had JAWSM compilation in flight. The full Test262 sweep and other
builds contributed memory pressure. The project release profile uses ThinLTO,
while the dev profile already disables debug information.

In an isolated experiment with an uncommitted string-method change, a complete
release CLI built successfully in an 8 GiB, no-swap scope using three Cargo
jobs, these overrides, and the existing partially populated target directory:

```sh
CARGO_BUILD_JOBS=3 NIX_HARDENING_ENABLE='' \
  CARGO_TARGET_DIR=/data/ferro-string-html-target \
  scripts/cargo-memory-guard.sh build --release --bin ferroscript \
  --config 'profile.release.package.jawsm.opt-level=0' \
  --config 'profile.release.lto=false'
```

The build took 2m44s. Systemd reported a 7.9 GiB group peak, including the
build's children and cgroup-accounted memory. A rustc wrapper measured the
JAWSM compiler process at 6,610,972 KiB maximum RSS. The resulting CLI ran the
`parse-int.js` smoke test. The two profile changes were tested together, not
independently, and this is not a runtime-performance or full-conformance
comparison. They are not the project's default release settings.

These `rustc` figures are for building Ferroscript, not for compiling user
JavaScript. Compiling the 4,782-byte `bigint-submul.js` fixture to Wasm with
the experimental release CLI took 0.76s and peaked at 68,028 KiB process RSS;
the debug CLI took 5.68s and peaked at 88,352 KiB. These are single small-input
measurements, include the complete Ferroscript process, and do not measure
larger projects or Wasm execution. Output modules were about 0.5 MB.
The same release CLI compiled JavaScript Zoo's 29,900-byte Navier–Stokes
source in 0.99s at 77,588 KiB peak RSS, producing a 580,120-byte Wasm module.
This is another single compilation sample, not an execution or TypeScript
memory measurement.

JAWSM's `wasm!` invocation generates Rust code that constructs the entire
runtime module in one function. Splitting that generated builder, or encoding
the generated module more compactly, may reduce the large compiler workload;
that architectural hypothesis requires a measured implementation and checks
that generated Wasm behavior is preserved.

An isolated prototype based on `614e00d` split the generated Wasm-function
constructors into individual non-inlined Rust functions. With the normal
release optimization and ThinLTO settings, a JAWSM library compilation
finished in 14 seconds and its rustc peaked at 1,411,136 KiB RSS. A subsequent
warm CLI build and link peaked at 1.4 GiB for the entire scope and took 1m15s;
it reused the prebuilt JAWSM library and other cached dependencies. The CLI
passed the `parse-float.js` and `bigint-submul.js` smoke tests. The earlier
unsplit runs used a slightly different source tree, and full generated-module
equivalence and broader conformance have not yet been checked.

The function-builder split is now enabled. On the BigInt bitwise source at
`e03dbc3`, a single-job, non-incremental `test262` profile build with warm
dependencies reached a systemd scope peak of approximately 7.24 GiB under an
8 GiB/no-swap limit. A 7 GiB attempt on the immediately preceding version
was killed within its scope. With the split, a build of the same runtime
completed under 7 GiB/no-swap and the observed scope peak was approximately 0.91 GiB;
the build step took 45 seconds, versus 49 seconds for the unsplit 8 GiB run.
These are local cgroup measurements, including Cargo, rustc, and cached pages,
not a clean-build benchmark or a measurement on GitHub-hosted runners. The
unsplit command ran several targeted test binaries; the split command ran one.

The split preserves generated function insertion order. Its macro regression,
representative execution tests, and a 56-variant Test262 bitwise selection
passed with the same structured outcomes as the unsplit binary. The generated
Wasm bytes are not deterministic across repeated invocations even without the
split, so byte-for-byte comparisons do not establish equivalence here.
