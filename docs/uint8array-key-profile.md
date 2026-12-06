# Uint8Array numeric-key allocation profile

The ignored `host::uint8_fallback_probe::measure` diagnostic compiles four
otherwise identical scripts. Each creates a two-byte view and reads one key
ten times. It instruments Wasm GC allocation instructions and counts host
imports, including runtime initialization. It reports allocation operations,
not bytes, retained memory, or throughput. The valid integer read returns a
Number while the other reads return `undefined`, so the comparison across
different keys is descriptive; the before/after comparison for the same key
uses the identical program.

Measured in debug mode with Wasmtime 50:

| Key | Host calls before / after | GC allocation operations before / after |
| --- | ---: | ---: |
| `'0'` | 1 / 1 | 2,216 / 2,216 |
| `'01'` | 1 / 1 | 2,266 / 2,236 |
| `'1.5'` | 11 / 11 | 2,266 / 2,266 |
| `'Infinity'` | 1 / 1 | 2,236 / 2,236 |

The redundant-zero fast path saved 30 guest GC allocation operations across
ten `'01'` reads. The noninteger fallback still uses the host decimal
formatter: the fractional program performed ten more host calls than the
otherwise similar integer program. These measurements do not include host
allocation counts or demonstrate a latency improvement.

On the integrated tree, the same after-change diagnostic reported 2,233,
2,253, 2,283 and 2,253 GC allocation operations respectively, with the same
host-call counts. Those totals include the additional integrated startup work;
they are not a before/after comparison on that tree.

To run the probe on the commit containing this file:

```sh
RUSTC_WRAPPER= CARGO_BUILD_JOBS=8 CARGO_TARGET_DIR=/tmp/offscript-key-profile \
  NIX_HARDENING_ENABLE='' scripts/cargo.sh test --locked --lib \
  uint8_fallback_probe::measure -- --ignored --nocapture
```

The recorded before measurement used the isolated candidate revision
`553eb0d`. To repeat the comparison using the published integrated parent
`3273f46`, run the following from a checkout of the commit containing this
file. Startup allocation totals may differ because the integrated parent also
contains other features; compare the same key on the two revisions.

```sh
git worktree add --detach /tmp/offscript-key-before 3273f46
git diff 3273f46 HEAD -- src/host.rs > /tmp/offscript-key-probe.patch
git -C /tmp/offscript-key-before apply /tmp/offscript-key-probe.patch
cd /tmp/offscript-key-before
touch vendor/jawsm/src/lib.rs vendor/jawsm/src/wasm.rs src/host.rs
RUSTC_WRAPPER= CARGO_BUILD_JOBS=8 CARGO_TARGET_DIR=/tmp/offscript-key-before-target \
  NIX_HARDENING_ENABLE='' scripts/cargo.sh test --locked --lib \
  uint8_fallback_probe::measure -- --ignored --nocapture
```

Use isolated Cargo targets when switching worktrees to avoid stale artifacts.
The original captured runs are `/tmp/offscript-uint8-fallback-metrics.log` and
`/tmp/offscript-uint8-fast-metrics-final.log`.
