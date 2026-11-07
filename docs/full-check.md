# Overnight correctness sweep

Started at `41c09d51`; frozen trunk-status reference has 91,698 variants /
91,595 passes. Merged subsequent trunk `3b1c4b94` in `8025cc2c` and reran its
class/arrow/Annex B directories at both optimizer settings (10,173 variants).
Current trunk-status at `3b1c4b94` has identical statuses to the frozen reference.
Final runtime source: `a62aa580`; executable SHA-256
`9229a7d7566a7b5d2749911aace570a5efe1b5dbcfe027afc63e651c3ddbdc29`.
No protected ledgers, runners, gates, adapters or agent scripts changed.

## Results

| Check | Result |
| --- | --- |
| Initial full Test262, threshold 2, unoptimized | 102,994 variants; 96,724 pass; 139 reference-pass losses |
| Initial full Test262, threshold 2, shipping | 102,994 variants; 96,734 pass; 126 reference-pass losses |
| Baseline full non-tiered, unoptimized | 102,994 variants; 96,830 pass; 13 reference differences |
| Baseline full non-tiered, shipping | 102,994 variants; 96,845 pass; zero reference losses |
| Final full tiered, unoptimized | 102,994 variants; **96,872 pass; zero reference/native-pass losses** |
| Final full tiered, shipping | 102,994 variants; **96,875 pass; zero reference/native-pass losses** |
| Final reference-loss file selection | 148/148 pass at both settings, genuinely tiered |
| Additional staging selection | 15/15 pass in a genuine shipping tiered batch |
| Final encoded tier 0, threshold 2 | 1,012 cases pass; 13,603 interpreter entries / 5,044 compilations |
| Final independent corpus, inf | 1,012 cases; zero inherited failures or regressions; zero native promotion |
| Full native JS, both settings | 1,012 cases pass from 506 scripts |
| All integration targets | Clean `test --tests` exits 0; 333 binaries, zero failures (includes native JS above) |

Every full Test262 run includes core, annexB, proposals, intl402, staging and
harness. Reports, full comparisons, runtime witnesses and first-parent bisect
logs are under `target/full-check/`; log headers identify report directories.
`docs/full-check-variants.tsv` records every initial reference-pass loss plus
optimizer-matched native-pass/tiered-fail variant: **154/154 pass in both final
tiered runs**. Every reference passing variant is present in the selection.
Final reports: `target/test262-agent/20261107T080124.085628882Z` (unoptimized)
and `20261107T080124.083182508Z` (shipping); both finished in 4,548 seconds.
The shipping report was recorded with `scripts/test262-progress.py record` in
`tests/test262-progress/625cde89167710566754736a73a172d27a3910a92887c1fd00ce1f32ca8227ae.json`.

Important validation correction: Test262 batch size 1 invokes the eager CLI
path even with threshold 2. Earlier single-case staging passes did not test
tiering. The 15 staging gaps were reproduced in genuine multi-file tiered
batches and repaired; they are not dismissed as batch accounting artifacts.

Commands use `scripts/agent-test262.sh --scopes core annexB proposals intl402
staging harness --jobs 8`, threshold 2, and optionally
`FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`. Full corpus tests select ignored lib tests
`tier0::tests::tier0_js_corpus` with `FERROSCRIPT_CHECK_ENCODE=1`, and
`embedding::independent_tests::tier0_independent_js_corpus` at inf. Cargo test
filters go after `--`. All integration targets use the explicit exception
`FERROSCRIPT_AGENT_ALL_TESTS=1 ... test --tests`, with
`FERROSCRIPT_JS_VARIANTS=default,unoptimized`. Scratch/TMPDIR stay in this
worktree. No push or checkpoint gate was run.

## Repairs and attribution

Each runtime repair has a tests/js regression and a separate fix commit.
Cache identities were bumped for tiered/native descriptor behavior.

| Repair | First-parent introduction / evidence |
| --- | --- |
| Stale JavascriptOptions / Request integration initializers | Source bisects `10238939` / `3e3b4916`; all targets compile |
| Annex B catch copies, suppressed typeof, catch Param flags, root declaration membership | Runtime bisect `c7ab4043`; official losses and encoded regressions pass |
| Missing Math.imul int32 dependency | Source bisect `10ce99a6`; mixed-option integer/BigInt targets pass |
| Mandatory optional-chain receiver checks | Runtime bisect `3f712167`, parent `6dafff16` passes |
| Arrow var environment, parameter arguments restrictions, body lexical eval separation | Runtime bisect `c7ab4043`; original eval losses and new arrow cases pass |
| Spread initializer spills preserve var hoisting | Runtime bisect `3f712167`; parent `6dafff16` passes; both spread targets pass |
| Promise.then length/name metadata and order | Mixed source/runtime bisect `25c3652f`; paired runtime edge confirms parent passes / merge fails; 11 tests pass |
| Dynamic argument index re-resolved after map materialization | Source bisect `fd4ce150`, paired runtime edge: parent 22/22, merge 9/22, repaired 22/22 |
| Non-simple body var arguments copies parameter-environment value | Source bisect `044d8664`; encoded and inf regressions pass |
| Computed class field NamedEvaluation | Source bisect `8dff3543`; official four variants and string/numeric/Symbol regressions pass |
| Eval super assignment/update leaves no extra receiver on Wasm stack | Source bisect `9c45b6b3`; Wasm witness, encoded and inf regressions pass |
| Captured-cell structural integration checks accept direct entries access | Source bisect `60e0f4c6`; runtime aliasing and focused target pass |
| Boa sloppy let labels/named functions and parenthesized simple pattern targets | Pre-existing parser gaps exposed by native/tiered parser split; focused and official staging cases pass |

Source bisects identify code introduction; only entries explicitly marked
runtime or paired runtime claim an executed historical pass/fail boundary.
Direct-eval regressions use guarded `(eval)(...)`, preserving direct eval and
the original script context while allowing the ordinary module test path.

Integration maintenance retains semantic assertions while updating supported
syntax/regexp syntax, parser diagnostics, permitted sloppy function properties,
Math.hypot tolerance, String.replace coercion order, Promise internal state,
symbol integrity checks, post-shrink typed-array copy prefixes, Proxy invariants,
and structural compiler instrumentation. Cached captured cells may use helpers
or direct entries-array reads/writes; runtime aliasing assertions remain exact.

## Cost review

Catch flags reuse metadata. Global declarations use a compact sorted name-ID
vector, relocated in place. Optional reads keep their non-null fast path.
Spread spills apply only to opaque spread/suspension initializers and release
the temporary root. Promise metadata uses existing lazy slots. Computed names
reuse the evaluated field key; super assignment removes an unnecessary stack
value. Argument-key repair adds one lookup only during lazy materialization.
No new pool, cache, host crossing or unbounded retention was introduced.

Lexical scope creation runs per activation: bulk-fill one exact-size entries
array instead of growing it and repeating declaration lookups. Scope layout is
unchanged; keys come from unique immutable compiler metadata, and lookup indexes
remain lazy. Quiet CPU 18, one warmup and three interleaved inf runs, reference
`8025cc2c` versus the scope/eval repair: 4-binding median runtime **64 -> 56 ms**;
64-binding **109 -> 77 ms**. Peak process RSS **54,516 -> 50,136 KiB** /
**54,832 -> 50,432 KiB**; minor faults **3,457 -> 3,446** / **3,584 -> 3,484**.
JS timing excludes preparation; process RSS includes fixed runtime/code, live
data, retained capacity and temporaries, not just live heap. General parameter
scope declarations and required reflection materialization remain costs.

Final versus original baseline generated Wasm: whole modules +94 bytes on both
4/64-binding workloads (under 0.01%); lazy modules unchanged at 4,182/8,888 bytes;
shared runtime +179 bytes (1,560,682 -> 1,560,861). Function counts unchanged.
`scope-measure.json` and `code-size.json` contain measurements. These are focused
measurements, not a broad performance-gate claim.

## Unchanged-trunk verification

Merged current `test262/trunk` at `90b5bdd8` in `6e667503`. The merge has
an identical tree to its first parent: trunk incorporated this lane's existing
repairs and evidence. Runtime sources (`src`, `vendor`, Cargo manifests) are
unchanged from checked runtime `a62aa580`; the later binding integration test
repair is included in the clean all-tests run.

Recomputed both complete full-report comparisons against current trunk-status:
91,698 reference variants, no status changes, zero reference-pass losses.
Full reports retain 102,994 variants and the pass totals above. The preserved
`deliverable-ferroscript` SHA-256 matches the recorded executable. Encoded,
independent, clean all-tests and binding-check exit files are zero. The older
`integration.exit` and `final-all-tests.exit` belong to superseded failing runs.
Evidence: `target/full-check/recheck/current-evidence.json`. No test rerun was
needed for the identical source/tree; the results table records prior executions.

## Remaining / handoff

All requested runs are complete. Trunk rechecked at `90b5bdd8`; no new code.
`agents.py check --path .` and `git diff --check` pass. Integrator runs the
checkpoint/performance gates; none were run in this lane. Existing Test262
failures remain (6,122 unoptimized / 6,119 shipping), with no lost passing
variant. Known outside-reference issue:
script-level arrow new.target through opaque indirect eval is accepted on both
the original baseline and repaired native executable; witness logs are
`indirect-eval-baseline-witness.log` / `indirect-eval-native-witness.log`.
This is pre-existing and remains outside this regression sweep's fixes.

Merge-queue directories: `annexB/language`; `language/eval-code`,
`language/global-code`, `language/statements/switch`, `language/statements/class`,
`language/expressions/{optional-chaining,class,array,object,arrow-function,async-arrow-function}`;
`built-ins/Array/prototype/{every,filter,map,reduce,reduceRight,some}`,
`built-ins/Promise/prototype/then`, `built-ins/Math/imul`; `staging/sm`.
