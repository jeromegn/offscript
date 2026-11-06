# prep-wall integration

Branch `agent/prep-no-boa`; merge base `4306de2c`, previous head `03d13803`,
merged `agent/prep-wall` at `02273996`. No lazy body emission was added.

## Resolution and costs

All session 3–4 direct classes, objects, templates, suspension creators,
regexps, promotion batching and identities remain. The catalog conflict also
retains source-aware static-method spans and class/private metadata.

The merged preparation path keeps foldhash indexes, estimated semantic table
capacities (no Counter walk), static names in the catalog walk, shared runtime
views, streamed ASCII positions, compact placement indexes, bulk UTF-16
placement, moved name buffers and the bounded immutable recipe ABI lookup.
Capture keys use the same preparation-scoped direct name cache as other keys.
Class-source positions also use ASCII byte counts with the UTF-16 fallback.

Initializer callbacks can share end offsets with their nested expressions;
creation indexes therefore retain `(start, end)` keys with foldhash. Descriptor
IDs and site addresses derive from sorted active order. Constructor IDs use
binary search in that existing vector, avoiding another per-script hash index.
The combined lazy cache identity is `tier0-direct-preparation-v60-prep-wall`.

Expected savings are fewer full walks, repeated hashes, name conversions,
allocations and buffer copies per script/function/recipe. Metadata and name
caches die with preparation; the ABI lookup is process-wide but bounded by its
fixed vocabulary. No new unbounded source or Store retention was introduced.
Eager bytecode emission and final contiguous data consolidation remain costs.
No resident-memory saving is claimed from allocation reductions alone.

## Verification

Full linked corpus: 762 cases at inf (`FERROSCRIPT_CHECK_ENCODE=1`) and 2;
758 pass in each setting. Both compiler configurations run. Independent inf:
762 cases at each of inf and 2, the same four failing variants. Infinity's
no-native checks remain enabled. All failures are the two fixtures
`class-constructor-locals.js` and `tier0-class-body-context.js`, in both compiler
configurations. They include derived-constructor arrows reading `this` before
`super()` without the expected ReferenceError.

Full library: 335 passed, 5 failed, 19 ignored. The failures are
`tier0_data_entry_reuses_code_and_keeps_completion_private`,
`direct_preparation_links_interpreted_and_first_call_native_functions`,
`interpreted_factory_can_keep_its_child_native`,
`one_shot_backedges_wait_for_another_entry_without_osr`, and
`tier_boundaries_execute_and_tier_up`. Their assertions still expect older
selection/entry counts, native regexp fallback or the old unindexed entry ABI.

A separate package snapshot of `03d13803`, verified to contain v59 rather than
the merged v60 cache string, reproduces all five library failures (335/5/19).
The two class fixtures reproduce in focused linked and independent tests at
both inf and 2. Thus these failures precede the merge; tests are unchanged.
The initial temporary snapshot shared the executable name and was discarded;
only the distinct `ferroscript_premerge` executable establishes this comparison.

Logs are under `target/prep-wall-merge/`; scratch is not committed. The agent
workflow check and diff whitespace check pass. No checkpoint gate or Test262
campaign was run.

## Measurements

One source-cold page sample, shared engines/runtime cached, one compiler
thread, CPU 12: **1,689,895,472 instructions**, 0.3518 s, 236,244 KiB peak RSS;
output `object,object,object,undefined`, one heat promotion (46 source bytes),
zero native creation helpers or first-call native bodies. Supplied previous
checkpoint was 3.693G; this is a historical comparison, not a paired sample.
The page still eagerly prepares 15,602 function bodies.

Preparation driver: `bench/tier0/prepare-measure.py --phases=total --details=none`,
CPU 12, serial after this worktree's tests/builds. Both required driver binary
roles use the same current probe, yielding two samples per configuration;
the table reports their median, not a before/after comparison. QuickJS-NG
has one compile-only sample per source; wall times are secondary on this host.

| Source | CLI instructions | Bowser instructions | QuickJS-NG | Bowser vs QJS |
| --- | ---: | ---: | ---: | ---: |
| base.js | 1,558,394,100 | 1,558,298,442 | 1,587,877,381 | -1.86% |
| typescript.js | 2,345,340,295 | 2,345,219,834 | 2,250,810,515 | +4.19% |

Both use the shared entry with 4,096 native-text bytes. Unit Wasm sizes:
base.js 3,686,877 bytes; TypeScript 5,212,718 bytes. The single page peak RSS
is evidence of current process memory, not a demonstrated memory reduction.
Receipts: `target/prep-wall-merge/{e2e,prepare}/results.json`.

The build wrapper fixes the profile name to `test262`. Measurement probes were
built with `scripts/agent-cargo.sh build` and Cargo config overriding that
profile to inherit release, opt-level 3 for all crates including jawsm, thin
LTO, no debug assertions or overflow checks. Binaries were copied into scratch
before normal test builds. Existing `target/release` binaries predated the
previous head and were excluded from comparisons.

## Handoff

Lane-check Test262 directories: language/statements/class,
language/expressions/class, language/expressions/object/method-definition,
language/expressions/tagged-template, language/expressions/generators,
language/expressions/async-generator, language/expressions/async-function,
language/expressions/async-arrow-function, language/eval-code.

Next: integrate lazy-emit's prep-wall merge, then adapt lazy emission to this
direct path. Keep class/suspension/regexp contexts and per-script identities.
The pre-existing Cargo.lock ordering-only edit is excluded from this commit.
