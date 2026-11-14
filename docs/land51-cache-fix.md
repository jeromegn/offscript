# Combined start-up / compression cache publication fix

The failure on `aebcafa1` is cache publication, not record decoding or option
bit overlap. `strace -f -e openat` reports `ENAMETOOLONG` when writing a hinted
TypeScript linked unit. Its final basename is 246 bytes; the old temporary
basename (`.<final-name>.<seven-digit-pid>.tmp`) is 259 bytes, beyond this
filesystem's 255-byte component limit. The failed write is deliberately
nonfatal, so execution succeeds but the next visit recompiles the unit.
The native-by-Wasm artifact can still reload, masking that frontend work.

The compression feature bit extends the default option word from six to eleven
hex digits (`3c3fff` to `800003c3fff`). The fresh-zero code-generation tag adds
13 bytes. Without compression the temporary name is 254 bytes; without the
fresh-zero tag it is 246 bytes. Each branch fits separately. The Fetch and
compression bits are distinct; no header or validation format mismatch was found.

`FileStore::write_with` now uses `.<SHA-256(final-name)>.<pid>.tmp` (77 bytes
with the observed PID), then atomically renames to the unchanged final name.
The digest only names a temporary file: cache identity, algorithms, configuration
bits, final names, permissions, exclusive creation, validation and eviction are
unchanged. Existing cache records remain readable. A unit test publishes and
replaces a 255-byte final key, verifies the old open inode remains readable and
checks no temporary file remains.

Ordinary `.js` and `.mjs` native unit caching was **not** broken in the combined
tree. Direct diagnostics on the unfixed combined binary and the retained
pre-compression release binary both show zero frontend and Wasmtime compiles on
second and third visits. Removing only the native-by-source shortcut forces the
second `.js` visit to read its Wasm unit: it reports `unit: loaded from the cache`
and still compiles nothing. The third `.js` visit uses the native shortcut, so
absence of that unit message alone is not evidence of a cache miss. `.mjs` also
loads its unit with zero compiles. The new CLI regression explicitly checks the
forced unit path for both extensions. The existing TypeScript regression still
checks both hint population orders and distinct hint identities.

Reproduction logs, strace and raw measurement receipts are in
`target/land51-fix/`; profiles and large raw files are not committed.

The fixed release CLI restores the hinted TypeScript unit on both repeat visits:
zero JS-unit compiles and zero Wasmtime compiles. TypeScript checking and
JavaScript emission still run as before. Three observed warm tiered
page visits likewise show no compile phases and report
`tier-up compiles settled at exit: 0` with `FERROSCRIPT_LOAD_CPU=1` and
`FERROSCRIPT_TIMINGS=1`. These diagnostics are separate from timed measurements.

## Release page confirmation

Both arms include the temporary-name fix. Control sets
`FERROSCRIPT_SKIP_FRESH_ZERO=0 FERROSCRIPT_MAP_LINK_HEADER=0 FERROSCRIPT_MAP_LINK_NAMES=0`;
enabled sets all three to `1`. The other settings are defaults. This measures
the approved fault optimizations in the combined tree. The release CLI was built
with `scripts/agent-cargo.sh rustc --release --locked --offline --features test262-cache --bin ferroscript`.

| Warm tiered page, whole process | Control | Enabled |
| --- | ---: | ---: |
| Wall, ms (30 warm medians) | 23.415 | 22.603 |
| User, ms | 11.731 | 11.296 |
| System, ms | 11.974 | 10.767 |
| Minor faults (task accounting) | 4,850 | 4,530 |
| User instructions, M (9 medians) | 126.192 | 123.079 |
| Kernel instructions, M | 26.844 | 25.799 |
| User cycles, M | 60.958 | 59.542 |
| Kernel cycles, M | 51.703 | 48.946 |
| Peak RssAnon, KiB (9 sampled medians) | 17,388 | 16,028 |
| Peak RssFile, KiB | 26,656 | 26,632 |

Median **paired** wall saving: **0.835 ms**, with an empirical paired-median
bootstrap interval of 0.635–1.170 ms (20,000 resamples, seed 51). The initial
nine-pair timing pass gave 0.423 ms and contained a roughly 10 ms descheduling
outlier; it motivated the larger confirmation. Both cohorts, including their
outliers, are retained in [the small measurement receipt](land51-cache-fix.json).
The first confirmation pair had 15/20 major faults and is excluded from the
warm estimate; its raw samples and rejection reason remain in the receipt.
The remaining 30 pairs have zero major faults. Warm timing outliers are retained.

The integrated runtime still benefits, but its **net** fault and anonymous-RSS
savings are smaller than the preceding round's approximately 600 faults and
2.4 MiB: here they are 320 faults and 1,360 KiB. An untimed `LOAD_CPU` diagnostic
shows 1,242→625 faults in source preparation/restoration, then 2,052→2,348 during
top-level execution. Thus about 296 first touches appear later. The precise
allocation responsible for that shift was not re-profiled in this integration
fix. The whole-process table includes it. File-backed RSS is effectively flat;
no memory saving is inferred from moving bytes between RSS categories.

Method: `docs/startup-faults-round2/measure.py` with `--variants old,all --cases page-tiered`,
9 instruction/RSS pairs, then 31 timing-only pairs (30 zero-major pairs analyzed). Each arm was
warmed twice in one private 0700 cache. `prime.py land51 target/release/ferroscript`
explicitly evicted/primed private files and verified 100% residency; source and
binary were primed without eviction. All analyzed warm samples have zero major faults; the rejected cold pair is
retained explicitly in the receipt. An earlier incomplete pass with major faults was discarded
and the private cohort re-primed. RSS is sampled separately from timing; the
inherited `ru_maxrss` value is not used.

Target CPU 3, observer CPU 15. Before each block, three 250 ms intervals require
host CPU use below 20% and CPU 3/19 below 12%; timed blocks at or above 22% host
use are rejected. Two confirmation blocks were rejected for host load, plus the cold pair noted
above. Analyzed confirmation blocks had median host CPU use 13.62%
(9.72–21.02%); one-minute load 7.60–11.67.
Other agents were active; high-load periods were spent on checks or waiting.

## Checks

Each complete Cargo suite ran once in the foreground, with a 1,800-second
timeout, its own log, and the agent wrapper's memory-capped scopes (4 GiB build,
8 GiB test). No source changes followed those suites.

| Command | Result |
| --- | --- |
| `scripts/agent-cargo.sh test --test cli` | 25 passed |
| `scripts/agent-cargo.sh test --lib` | 553 passed, 28 ignored |
| `scripts/agent-cargo.sh test --test js_regressions` | 803 passed |
| `python3 scripts/agents.py check --path .` | passed (exit 0) |

The repository check uses a 300-second timeout and a 1 GiB scope. Logs are
`target/land51-fix/{cli,lib,js_regressions,agents}.log`. No Test262, merge or push
was performed. The change adds a stack-based digest calculation per publication
and replaces the old long temporary string allocation with a bounded shorter
one; it adds no retained state or work on cache hits.


---

The raw measurement file this note links to is not on `main`. It is on branch `agent/land51-fix` at commit `9a8c4efd`.
