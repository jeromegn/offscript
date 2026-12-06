# Property membership allocation profile

The ignored `host::membership_allocation_probe::measure` diagnostic compiles
and runs the same JavaScript program on each revision. It checks a present
numeric index in a dense array 100 times, with normal compiler options, and
counts executed Wasm GC allocation instructions and host imports. Counts
include startup and are not bytes, retained memory, or throughput.

| Revision | Host calls | GC allocation operations | Number allocation operations |
| --- | ---: | ---: | ---: |
| Before (`7a4877a`) | 1 | 2,572 | 6 |
| After | 1 | 2,380 | 6 |

The after run executes 192 fewer GC allocation operations across the whole
program. The totals include startup, including the new `Reflect.has` builtin,
so the difference is not a per-operation allocation count. This measurement
does not establish a latency or RSS change.

An identical minimal JavaScript program compiled to 423,547 Wasm bytes before
and 424,242 bytes after, an increase of 695 bytes. This is an artifact-size
check, not a measure of runtime memory.

To run the after probe from the commit containing this file:

```sh
RUSTC_WRAPPER= CARGO_BUILD_JOBS=8 CARGO_TARGET_DIR=/tmp/offscript-membership-after \
  NIX_HARDENING_ENABLE='' scripts/cargo.sh test --locked --lib \
  membership_allocation_probe::measure -- --ignored --nocapture
```

To run the same diagnostic on the before revision:

```sh
git worktree add --detach /tmp/offscript-membership-before 7a4877a
git diff 7a4877a HEAD -- src/host.rs > /tmp/offscript-membership-probe.patch
git -C /tmp/offscript-membership-before apply /tmp/offscript-membership-probe.patch
cd /tmp/offscript-membership-before
touch vendor/jawsm/src/lib.rs vendor/jawsm/src/wasm.rs src/host.rs
RUSTC_WRAPPER= CARGO_BUILD_JOBS=8 CARGO_TARGET_DIR=/tmp/offscript-membership-before-target \
  NIX_HARDENING_ENABLE='' scripts/cargo.sh test --locked --lib \
  membership_allocation_probe::measure -- --ignored --nocapture
```

Use isolated Cargo targets for the two worktrees to avoid stale artifacts.
