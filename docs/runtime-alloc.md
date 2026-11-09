# Runtime allocation and strings lane

Session at 8ec2354f: compact private JSON reviver records and delayed token
source strings. Earlier landed empty JSON/join allocation work is preserved
in git history; the private-memory baseline and ownership breakdown remain in
[mem-private.md](mem-private.md).

## Cost, representation and lifetime

A tracked parse previously allocated an ordinary Object (48 B) and its values
backing (32 B) per parsed value, plus a primitive source String/backing held
through the entire walk. A private JSONParseNode now stores value, children,
shared input and token offsets in one 32 B GC allocation. Source strings are
created when visiting unchanged primitives. All public context objects remain
fresh, with ordinary writable/enumerable/configurable source data properties.

Nodes are immutable, internal and inaccessible to callbacks. Child arrays,
like child objects, have null prototypes: extending the result array cannot
run user getters against the private tree. Captured accessors read records;
the existing JS traversal preserves key snapshots, array lengths, current-value
reads, SameValue, holder identity, deletion and CreateDataProperty behavior.
A cached SameValue result is safe across recursion because only containers
recurse, and their node identity does not change when their children mutate.

The shared input remains rooted for the active reviver walk, including after
reentrant parses or nested parser errors. A large ToString-produced input may
therefore live longer than its eager token copies did.
No cache or permanent root is added. Normal return or exception releases the
walk and its tree. Returned source substrings use the existing copy/view rule
(at most 4x retained units for long views); tiny contexts cannot retain arbitrary
large inputs. Input strings keep ordinary immutable-string aliasing semantics.
No unit format change, added host crossing or collector policy change.

## Private memory and instructions

Own release binaries: before 040590499f377410, final 7c62711842c7f11a;
supplied main: 3b5e5455b04111f5. Ready runtimes were primed untimed per binary;
units were primed for warm runs. Private peak is sampled max(Anonymous,
Private_Dirty), avoiding overlap; unit files were fsynced untimed. Three warm
samples, three cold app-json samples, CPUs 20–29 on the shared host. No wall
or cycle claim. `trial` receipts are the fresh session baseline, as recorded
in manifest.json; the stale `before` receipt is excluded.

| Warm private peak, MiB | Own before | Final | Supplied main |
| --- | ---: | ---: | ---: |
| app-json | 69.64 | 51.67 | 64.50 |
| app-mapset | 15.39 | 15.42 | 15.15 |
| app-objects | 11.63 | 11.65 | 11.61 |
| app-functional | 15.15 | 15.21 | 15.15 |
| tooling-uglify | 34.79 | 35.20 | 35.11 |
| octane-gbemu | 21.29 | 21.30 | 21.26 |
| octane-mandreel | 43.16 | 43.11 | 42.19 |
| octane-typescript | 90.41 | 90.73 | 90.39 |
| page | 34.43 | 34.40 | 34.39 |

Empty-control private peaks are 3.31 / 2.85 MiB (before / after); subtracting
them gives app-json incremental private 66.33 -> 48.82 MiB (-17.50 MiB).
App-json saves 17.97 MiB raw warm (25.8%) and 17.43 MiB cold
(80.34 -> 62.91 MiB). Against supplied main, warm saves 12.83 MiB.
GC capacity/residency falls 63.81 -> 46.38 MiB; peak post-GC occupancy
51.76 -> 41.76 MiB. Collections increase 304 -> 476 with the smaller heap.
Warm instructions: 54.240093 -> 54.354796G (+0.211%), versus main
55.679478G (-2.379%). Other private-memory differences are below 0.42 MiB;
no improvement is claimed for those targets or the shared runtime mappings.

## Zoo instruction set and startup

Three warm counts per kernel, same binaries and fixed work; process instructions.

| Kernel | Before G | Final G | vs own | vs main |
| --- | ---: | ---: | ---: | ---: |
| crypto | 0.903061 | 0.903110 | +0.005% | -1.728% |
| deltablue | 1.301862 | 1.309719 | +0.604% | -9.942% |
| navier-stokes | 1.944677 | 1.944726 | +0.003% | -1.784% |
| raytrace | 1.459404 | 1.410247 | -3.368% | -4.852% |
| richards | 0.983741 | 0.983852 | +0.011% | -17.889% |
| splay | 4.014100 | 4.021223 | +0.177% | -4.554% |
| page | 0.341367 | 0.343024 | +0.485% | +0.779% |
| startup | 0.026156 | 0.026203 | +0.181% | +0.117% |

Page median faults: 7,327 -> 7,243; startup: 1,066 -> 1,043.
Runtime text remains 8,597,504 B; cwasm 12,277,744 -> 12,279,536 B
(+0.015%); Wasm 1,575,962 -> 1,580,934 B (+0.315%). Changes in unrelated
kernels can reflect code layout; only the JSON memory result is the targeted win.

## Correctness and audit

All seven JSON scripts pass directly with the final ready-runtime release CLI.
All eight application workload digests match baseline/main. Cold app-json's
six digests also match. Focused whole-module regression run: 14 variants pass
(default and unoptimized), including retained contexts, reentry, parser errors,
exact byte/wide/escaped source, negative zero, duplicate keys, mutation,
replacement/deletion, root primitives, holder identity and inherited getters.
The 1,000-record reviver probe (5,001 tracked values, 1,000 retained public
contexts) drops 121,349 -> 116,350 allocation operators (-4.12%). After a full
GC, live data is 933,072 -> 933,208 B (+136 B / four objects); no private
parse nodes remain. This small retained-data control is not a resident-memory
win. 474 library tests pass, 22 ignored. Threshold-2 encode-checked and
threshold-inf independently linked corpus selections each pass 14 cases;
the former records 150 interpreter entries and 15 compilations. Remaining
already-built checks used a blocking wait on the existing unit.0 lock, with
the same 8 GiB/four-thread scope limit, to avoid polling-slot starvation.

No Test262, merge, rebase, stash or push. agents.py check and diff checks pass.

## Remaining costs and receipts

Unchanged costs include parsed object/value arrays, private child containers,
fresh public contexts, returned source copies and reviver call scopes. The
collector still dominates JSON/TypeScript; its policy remains gc-major's area.
The page/Uglify native allocation ownership needs a separate profile before
changing malloc retention; their breakdown is in mem-private.md. Mandreel's
linear memory and cold compilation are separate from this GC record change.

Receipts: target/runtime-loop-work/private-s2/{manifest.json,measure.py,
trial/,after/,main/,cold-results.json,cli-correctness.json,*census*.log};
private-s2-{current,after}-gate/results.json and their precompiled runtime images.
Final checks: private-s2/{js-final,tier0-final,independent-final,lib-final}.log;
Mandreel controls: private-s2/{current,after,main}-mandreel/.
