# Preparation wall: small-script metadata

Branch `agent/prep-wall`, based on convergence `5373a006` (fast-forwarded
from `02273996`). Final code commit: `60e4c478`; test lifetime fix: `ba93f00b`.

## Outcome and measurement

Dom-shim falls 30.0% but **does not meet QuickJS-NG**: 3.696M against
2.461M instructions (+50.2%). The other eleven measured resources are below
QuickJS-NG. Base.js improves 11.4%; TypeScript improves 10.4%.

Release `tier0_prepare`, built with `scripts/agent-cargo.sh`; driver
`bench/tier0/prepare-measure.py --phases=total --details=none`, CPU 12,
three source-cold processes per binary/configuration, cached fixed runtime,
one compiler thread. Before is the merged candidate; table is Bowser,
in millions of user instructions. Both CLI/Bowser raw receipts and intermediate
wins are under `target/prep-wall/s5/`; final receipt is
`final-bulk-measure/results.json`. Wall times on the shared host are secondary.

| Source | Before | After | QuickJS-NG | After vs QJS |
| --- | ---: | ---: | ---: | ---: |
| base.js | 1134.804 | 1005.445 | 1587.878 | -36.7% |
| dom-shim.js | 5.280 | 3.696 | 2.461 | +50.2% |
| inline0.js | 64.231 | 51.268 | 137.039 | -62.6% |
| inline1.js | 13.125 | 12.885 | 36.895 | -65.1% |
| inline2.js | 2.942 | 2.578 | 4.822 | -46.5% |
| intersection-observer.min.js | 2.561 | 2.188 | 3.165 | -30.9% |
| network.js | 7.284 | 6.399 | 9.077 | -29.5% |
| scheduler.js | 4.266 | 3.666 | 5.139 | -28.7% |
| spf.js | 20.330 | 17.710 | 25.448 | -30.4% |
| web-animations-next-lite.min.js | 21.388 | 18.305 | 35.321 | -48.2% |
| webcomponents-sd.js | 33.741 | 28.290 | 45.754 | -38.2% |
| typescript.js | 1807.637 | 1619.439 | 2250.813 | -28.1% |
| **YouTube page sum** | **1309.953** | **1152.431** | **1892.997** | **-39.1%** |

## Implementation and cost model

- Deferred leaves use 16-byte host records instead of 496-byte symbolic
  `Body` values. Full bodies use boxes. Known counts reserve body/recipe
  tables; generated function IDs use foldhash and dense visitation.
- Catalog lookup keys borrow the parse/semantic session. The returned catalog
  owns its spellings. ASCII names sort before UTF-16 allocation; Unicode and
  lone-surrogate names retain UTF-16 ordering. Empty class/initializer walks skip.
- Direct ASCII catalogs use byte offsets as UTF-16 offsets. Native line/column
  indexing and non-ASCII indexing retain their general path.
- Exact-source anonymous, parameterless literal-return leaves can share immutable
  descriptors/headers within a script. Strictness and context guards apply;
  functions, names, prototypes and mutable properties remain independent.
  The sharing index borrows at most 128 bytes per key and dies with preparation.
- Request-local name caches inline up to 22 UTF-8 bytes; longer names own bytes.
  Initial reservations stop at 256 entries and then grow with actual demand.
  Global binding setup retains canonical keys instead of cloned names/lookups.
- Ordinary anonymous closures use `SiteClosure` to invoke the shared factory
  directly. Function sites have a 24-byte stride, with strictness at byte offset 20.
  Named functions, arrows, methods, constructors and suspending functions use
  the existing recipe path. Function-source descriptor prefix remains unchanged.
- Compact leaves write their independent 36-byte headers into one aligned raw
  block. This removes per-header allocation, raw-segment bookkeeping and frees.
  The block reserves 36 bytes per available body on demand;
  full bodies retain the general placement path. Native Body specialization
  statically eliminates the bulk branch. Final lazy cache identity is
  `tier0-direct-bulk-leaf-headers-v67`.

Every source still receives full oxc syntax, semantic and regexp validation.
Deferred first calls materialize bytecode; hot functions still tier up.
No new process cache, Store root or unbounded queue was added. The existing
symbolic cache retains its 256-entry / 4-MiB bounds.

## Memory and code

Whole-process compile-only peak RSS, medians of three alternating cached-runtime
Bowser runs on CPU 12 (raw samples: `final-extra/rss.json`):
- dom-shim.js: 60.18 -> 59.43 MiB.
- base.js: 157.25 -> 135.61 MiB.
- typescript.js: 190.88 -> 171.73 MiB.

These include the fixed engine/runtime/seed and temporary compilation capacity;
the measured application source is not executed. They do not measure application
runtime heap usage. The small-script figure is close to the fixed process floor.
The compact record, shared descriptors, borrowed keys and bulk header storage
reduce temporary ownership/capacity; final unit data still needs host/guest copies.
Probe text is 57,678,901 vs 57,718,321 bytes before (-39,420); data/bss also shrink.
Shared entry native text remains 4,096 bytes. Unit Wasm shrinks dom-shim
12,984 -> 11,008 bytes, base.js 1,647,141 -> 1,608,157, and TypeScript
2,488,068 -> 2,488,052. No isolated live-heap claim is made.

## Verification and integration

- Full `scripts/agent-cargo.sh test --lib`: 350 pass, zero fail, 19 ignored.
- Encode-checked linked and independent selections at infinity and 2:
  38 variants per run, all pass. Selection covers deferred bodies/factories,
  new compact/shared/site fixtures, names, positions, linked units and syntax.
- Infinity retains the deliberate BigInt native-child fallback: one body per
  compiler configuration. The new fixtures have no first-call native bodies;
  bytecode-backed no-native assertions remain enabled.
- New JS fixtures pass ordinary default/unoptimized compilation: 6/6 variants.
- Test262 threshold 2: `language/expressions/function` and
  `language/expressions/object`, 2,736/2,736 pass with and without optional passes.
- A parallel full-library run exposed a test-helper lifetime bug: it dropped an
  initial Artifact before instantiation could own its descriptors. The helper
  now retains the Artifact through start, then releases it. Cache bounds stay.
- `git diff --check` and `scripts/agents.py check --path .` pass.
  Checkpoint gates, Zoo and lane-check were left to the integrator.

Integrator Test262 selections: the two directories above, plus
`language/expressions/arrow-function`, `language/expressions/class`,
`language/eval-code`, and `language/global-code` for broader coverage.
Pre-existing Cargo.lock ordering edit remains uncommitted.

## Remaining gap / next step

Final single source-cold dom-shim windows (M instructions, nested/overlapping):
parse 0.406; scopes 0.260; catalog 0.294; static names 0.196; root emission 0.592;
reachable emission 0.146; direct preparation 1.903; data setup 0.943;
frontend 3.222; link 0.468. Raw windows: `final-extra/phases.json`.

The parse/scope budget (0.666M) is smaller than the remaining QJS gap (1.235M).
Next work should target direct catalog/name/data construction and root/link
bookkeeping, using a flat data writer or fewer temporary representations where
profiles justify them. Eager cold-key canonicalization still prevents map-local
collisions from causing first-call native fallback; removing it needs a correct
bytecode general fallback first. Source ownership copies, canonical byte-key
ownership, full root emission and final consolidation/registration remain costs.
