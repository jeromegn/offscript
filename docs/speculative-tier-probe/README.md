# Probe evidence and reproduction

The note is `../speculative-tier-probe.md`. `evidence.json` contains the summary,
all min/median/max measurements, original seven paired samples, input hashes,
native/Wasm function sizes and the exact estimate coefficients. CSVs retain
measurements and complete element/loop tables. `counts/NAME.json.gz` contains
both census runs (`n`, `0`; page only `n`) with per-site records, bytecode,
function directory and source spans.

`diagnostic.patch` applies to ea60795691db8cd58503025e62cf570f0f09be4c. It adds
measurement support only. It is not an engine feature proposal or shipping
implementation. No instrumented source is committed outside the patch.

Run from the worktree root, after applying the patch:

```sh
mkdir -p target/spec-probe/{bin,logs,counts,cache}
systemd-run --user --scope -q -p MemoryMax=24G -p MemorySwapMax=0 -- timeout 1200 \
  flock /data/ferro-agents/slots/build.0 \
  scripts/agent-cargo.sh rustc --release --locked --offline --features test262-cache --bin ferroscript
cp target/release/ferroscript target/spec-probe/bin/counters
cp target/release/ferroscript target/spec-probe/bin/kernels
cp docs/speculative-tier-probe/kernel.js target/spec-probe/kernel.js
cp docs/speculative-tier-probe/kernel-modes.json target/spec-probe/kernel-modes.json
```

Preserve an uninstrumented release as `target/spec-probe/bin/base` before
applying the patch. Build `examples/spec_wat.rs` and the existing
`examples/native_probe.rs` with the same scoped/locked agent-cargo release
command, selecting `--example NAME` instead of `--bin ferroscript`.
All scripts default to scratch in `target/spec-probe`, regardless of whether
they are invoked from here or copied there. Each runner must be scoped:

```sh
systemd-run --user --scope -q -p MemoryMax=8G -p MemorySwapMax=0 -- timeout 2400 \
  taskset -c 14 python3 docs/speculative-tier-probe/run_feedback.py
python3 docs/speculative-tier-probe/summarize.py
systemd-run --user --scope -q -p MemoryMax=8G -p MemorySwapMax=0 -- timeout 1800 \
  taskset -c 14 env SPEC_KERNEL_N=64000000 SPEC_KERNEL_LABEL=private-binary-name \
  python3 docs/speculative-tier-probe/run_perf.py kernels
# Likewise run_perf.py native, then run_perf.py tiered, without concurrent builds.
python3 docs/speculative-tier-probe/summarize_perf.py
python3 docs/speculative-tier-probe/combine.py
```

To reanalyse the committed census without rerunning, unpack each archive's
`n`/`0` object to `target/spec-probe/counts/NAME/VARIANT/feedback.json` first.
The summariser uses the repository's unchanged opcode lengths and names.
`method_sites.py` follows bytecode reaching definitions of method callees.
`specialize_real.py` consumes the original Richards unit WAT and site snapshot;
`restore_data.py` restores passive data omitted from WAT dumps. A changed
function-import list must **not** reuse old import-indexed non-collecting
metadata: use its `--data-only` option for such variants.

Each raw site has 128 little-endian u32 words (512 bytes). Relevant byte offsets:

| Offset | Meaning |
| --- | --- |
| 8, 12, 16, 20 | PC, record base, function ID, opcode |
| 24 | u64 executed count |
| 32, 36..48 | cardinality capped at 5; first four shape IDs (negative = unshaped kind), or call identities held in the side table |
| 56 | operand-pair bitmask: `1 << (left_type*4+right_type)`, SI/number/string/other = 0/1/2/3 (unary sites mirror the input type) |
| 64..120 | eight u64 counts: own, prototype 1,2,3,4,≥5, missing, opaque |
| 128..312 | 24 u64 receiver-kind × index-type counts; enum order in elements.csv |
| 320, 324 | last callee source descriptor address and lazy ID |
| 336 | rooted call-target table base + 1 |
| 340, 344..356 | code-target cardinality and first four code identities |
| 368 | function-valued named-read count (not used as the method-site classifier) |
| 376 | u64 taken backwards branches |
| 384, 392 | u64 integral results outside signed 31-/32-bit range |
| 400 | u64 explicit calls with non-null receiver |
| 408, 416 | u64 numeric-/cell-backed Array receivers |
| 424 | u64 observations without a compact receiver shape |
| 432, 440 | u64 ordinary own-data / writable-own-data observations |

Raw counters intentionally root up to four callees/site until Store destruction
and allocate a record for every executed PC. They are unsuitable as production
feedback storage. All performance numbers come from binaries without these
counters enabled.
