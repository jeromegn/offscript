# Full correctness at 71c6de16 and HTTP repairs

Merged trunk by fast-forward from `86a4d39a` to `840f1122`. Incoming parser,
function-catalog, deferred-emission and creation-outline changes require full
Test262 coverage. Runtime fixes in this lane affect HTTP builds only.

## Repairs and feature-enabled library triage

The requested `test --lib --features http-quickjs,test262-cache` reproduced
all eight reported failures: 457 passed, eight failed, 23 ignored.

- `98c441cf`: declare `$len` and `$i` in the HTTP logger replacement instead
  of assuming the ordinary logger still owns them. `522c697f` replaced that
  logger's loop with `fs_console_write`, removing its locals. This predates
  the current merge; source history identifies the cause without a runtime
  bisect. Five failures shared this invalid-WAT error, including async lowering.
  The new `tests/js/http-log-arguments.js` is also compiled and dispatched by
  the existing HTTP instrumentation test, so its HTTP path exercises the repair.
- `31083c30` and `71c6de16`: allocation diagnostics use the vendored copying
  collector's header, alignment and minimum-size constants. The old accounting
  missed `5e9e0d87` (12-byte header, eight-byte alignment). Its four-object
  fixture reported 160 bytes while Wasmtime's actual census was 112 bytes;
  corrected counters and census agree at 112. The constants dependency is
  optional and enabled by `http`, as well as available to development targets.
  A production integration build caught and corrected an initial dev-only
  dependency mistake; the failed build remains in the evidence.
- `63a5eafd`: the async lifetime test's 400 KiB assertion assumed the former
  four-byte string backing. Packed Latin-1 needs 131,072 bytes for this fixture.
  After the logger repair it measured live bytes `[274128, 438032, 438160]`:
  future-read/captured controls retain about 164 KiB more than the dead local.
  The updated assertion requires at least the actual backing size; it passes.

Two **pre-existing HTTP-only audit assertions remain failing**, explicitly
excluded from the final feature-library rerun rather than marked passing:

1. `feature_use::tests::primitive_strings_are_never_an_affix_of_a_trigger`
   rejects the numeric suffix of the existing HTTP helper `__fsIPv6`.
2. `feature_use::tests::runtime_preludes_never_name_the_regexp_entry_points`
   rejects `Name("search")` from the HTTP URL prelude's `URL.prototype.search`
   getter, which does not call the RegExp engine.

The assertions, selector and HTTP URL source are byte-identical to `0596349a`.
These are obsolete audit assumptions for the HTTP source inventory, not new
pass losses from the incoming merges. No production feature-selection policy
or audit exception was changed. The unskipped post-runtime-repair run had
462 passes / three failures / 23 ignored; the async assertion was then repaired.
With only the two named assertions skipped, all remaining feature-enabled
library tests pass: **463 passed, 23 ignored, two filtered out**.
The existing HTTP long-output integration regression also passes through a
normal production-library build.

## Full Test262

Both complete sweeps use code `71c6de16`, threshold 2, eight workers,
32-case batches, a 300-second timeout and all six scopes
(`core annexB proposals intl402 staging harness`). Shipping sets
`FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`. The default-feature CLI SHA-256 is
`4d8b00382c125e29932e3d83d2672d8b67325607d14e736c503f3eebcdf5c484`;
both reports record it and it remains unchanged after recovery.

| Setting | Variants | Passes | Reference / previous pass losses | Passing fallbacks |
| --- | ---: | ---: | ---: | ---: |
| Unoptimized | 102,994 | 96,875 | 1 / 0 | 33 |
| Shipping | 102,994 | 96,873 | 3 / 2 | 15 |

Both cover 53,616 files, with identical variant keys to the previous full
reports, zero missing/duplicate variants and no resumption. Elapsed times are
6,610 / 6,568 seconds; concurrent correctness runs are not performance evidence.
Reports: `20261108T075732.421447816Z` / `20261108T075732.421478764Z`.
Frozen reference: `840f1122` (91,698 variants), copied to the evidence directory.
Previous full source/reports: `0596349a`,
`20261108T042003.254536904Z` / `20261108T042003.255109483Z`.
Compact previous status maps were regenerated before testing.

All raw losses print `Test timed out` from `built-ins/Atomics/waitAsync`:
`bigint/true-for-timeout.js` strict unoptimized and both modes shipping;
`returns-result-object-value-is-promise-resolves-to-timed-out.js` sloppy shipping.
There are no new non-timing pass losses. All nine / seven gains against the
previous full reports are also Atomics timing variations.

Core recovery: **220/220 pass at both settings**, two workers, batches of eight.
Date recovery: **32/32 pass at both settings**, two workers, batches of two;
108 / 24 seconds. These selections have no passing fallbacks or runtime
singleton rows. Every raw pass loss and passing fallback has genuine tiered
batch coverage: **34/34 unoptimized, 18/18 shipping; zero uncovered**.
The 30 newly observed unoptimized Date fallback rows share a recorded execution
batch timeout at 300.004 seconds, exit -9; their focused tiered reruns all pass.
The remaining three / fifteen fallback keys also occurred in the prior reports.
Passing reruns do not erase the raw timing failures or prove they cannot recur.

Recovery reports, unoptimized / shipping:
`20261108T094758.268288854Z` / `20261108T094758.268902579Z` (core),
`20261108T094958.009228175Z` / `20261108T094958.008750013Z` (Date, staging enabled).
An initial partial pair was stopped because concurrent Cargo integration builds
replace the CLI. Reports `20261108T071331.705104059Z` /
`20261108T071331.703646457Z` are excluded; final sweeps waited for integration,
rebuilt the default CLI, and used its unchanged hash throughout.

## Corpora and integration

| Check | Result |
| --- | --- |
| Encode-checked corpus, threshold 2 | 1,082 cases, 14,991 interpreter entries / 5,353 compilations, zero failures |
| New logging fixture, encode checked at 2 | Two more cases, six interpreter entries, zero compilations / failures |
| Independent corpus, inf | 1,084 cases, zero unchanged off failures / regressions |
| Independent counters | All 1,084 rows: zero promotions, native contexts and native bodies |
| JS regressions, both settings | 1,084 cases from 542 scripts, zero failures |
| `test --tests`, including all JS regressions | 333 executables, exit 0, zero failure markers |
| Default-feature library aggregate | 454 passed, 22 ignored, zero failures |

Corpora use both default and unoptimized compiler settings. The full encode
run enumerated files before the new logging fixture was added; its separate
selection completes the 1,084-case inventory. Corpus counters are correctness
evidence, not a throughput or RSS comparison.

## Cost review and remaining work

The logger declares two integer locals once per compiled HTTP function; it adds
no per-request allocation, copy, lookup or host/Wasm crossing. Diagnostic layout
work still happens once per type during instrumentation; allocation sites keep
the same instruction shape with corrected constants. No cache, queue, retained
capacity or request-root lifetime was added. The memory assertion changes tests
only. No startup/RSS or runtime-speed improvement is claimed: 160 -> 112 bytes
is corrected measurement, not a reduction in actual allocations.

Evidence: `target/full-check/current-next/`. Commands are in `run-validation.sh`,
`run-final-sweeps.sh` and `run-sweeps.sh`; focused command logs, exit files,
`validation-summary.json` and Test262 audit data retain details. Initial wrapper
calls for some focused checks used their default temporary-file location; those
files were automatically removed. Subsequent calls explicitly set TMPDIR inside
this worktree. No checkpoint/performance gate, stash, push or protected-file edit
was performed.

Repository checks: `scripts/agents.py check --path .` and `git diff --check`.
Integrator recovery directories: `built-ins/Atomics/waitAsync`,
`language/{comments,identifiers}`, `language/{expressions,statements}/class/elements`,
and `staging/sm/Date`. HTTP repairs have library/integration coverage; HTTP is
not a Test262 API. Next session: merge trunk, compare against `71c6de16` and
these reports, and review the two obsolete HTTP audits before gating that
feature-enabled library configuration. Remaining risks are timing sensitivity
and existing non-passing variants; no new functional Test262 regression found.
