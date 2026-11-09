# Runtime arrays lane

Session baseline 5ba63d1a; earlier lane optimizations remain. Fixed work, ready runtime/unit caches,
CPUs 20–29, perf stat instructions:u. All scratch is under target/. No Test262 suite execution.

## Stable changes

| Change | Before G | After G | Change | Native helper bytes |
| --- | ---: | ---: | ---: | ---: |
| 2fa26f03 inline indexed ToInt32 | 252.406025 | 252.115103 | -0.115% | int32 index 1,536→1,936 |
| Common receivers before arguments | 252.115103 | 250.228927 | -0.748% | boxed getter 3,120→3,128 |
| Combine integer kind checks (zlib) | 136.428348 | 135.377890 | -0.770% | int32 index 1,936→1,896 |

Array integer-read micro, three reps: 87.684→84.483M instructions (-3.65%).
Large Int32 typed-read micro: 103.309→103.305M (flat). First change: zlib -0.212%.
Getter reorder: boxed typed reads -1.05%; boxed Array reads -1.18%; aliased strict arguments +5.03%.
The getter removes a brand check from Array/Object reads; arguments now pay two extra brand checks.
Combined kind guard: large integer micro -2.35%; Array integer micro +0.44% (still -3.22% from baseline).
NaN, infinities and magnitudes >= 2^63 retain the imported modulo helper.
No guest allocations, copies, caches, roots, backing layouts or lifetime changes.
Distributed core native .text size (8,577,024), cwasm (12,258,416) and Wasm (1,570,166) stay flat.
Final unit int32 helper grows 360 bytes from baseline; boxed getter grows 8 bytes (shipping core variant).

## Fixed-work matrix

Matching runtime-loop host profiles; table is the complete getter matrix.
Kind guard: five relevant workloads pass; full matrix and release-vs-main follow.

| Workload | Before G | Current G | Change |
| --- | ---: | ---: | ---: |
| box2d | 1.927761 | 1.923671 | -0.212% |
| code-load | 5.754981 | 5.743840 | -0.194% |
| crypto | 1.103259 | 1.102931 | -0.030% |
| deltablue | 1.455702 | 1.455625 | -0.005% |
| earley-boyer | 1.153391 | 1.152271 | -0.097% |
| gbemu | 9.465476 | 9.412009 | -0.565% |
| mandreel | 58.211664 | 57.058908 | -1.980% |
| navier-stokes | 1.983498 | 1.980375 | -0.157% |
| pdfjs | 3.860644 | 3.840515 | -0.521% |
| raytrace | 1.502933 | 1.502134 | -0.053% |
| regexp | 4.425154 | 4.414832 | -0.233% |
| richards | 1.202724 | 1.202715 | -0.001% |
| splay | 4.009895 | 4.009891 | -0.000% |
| typescript | 17.578180 | 17.571560 | -0.038% |
| zlib | 137.337941 | 136.428291 | -0.662% |
| plb-binarytrees | 0.172988 | 0.172977 | -0.006% |
| plb-nbody | 0.413880 | 0.411326 | -0.617% |
| plb-spectral-norm | 0.375555 | 0.375553 | -0.001% |
| page | 0.443656 | 0.442788 | -0.196% |
| startup | 0.026742 | 0.026712 | -0.112% |

Page is bimodal at 438.5/443.6M in both builds. Five-rep medians: 443.656→443.600M.
Warm-unit startup five-rep medians are flat (~26.7M). No page/startup RSS win claimed.

## Checks

Default/unoptimized whole-module element selection: 16 passed.
New conversion boundaries plus existing element-int32: four default/unoptimized executions passed.
Void-tail candidate: encode-checked threshold-2 corpus, four cases, 20 compilations, zero failures.
Reordered getter: default/unoptimized boxed index regressions pass, including strict/mapped argument aliasing.
Combined encode-checked threshold-2 / independent-inf corpora queued behind shared unit slots.
Expanded Float16/DataView/BigInt integer regression passes the lane CLI, including dynamic compilation.
A misplaced Rust filter started unrelated ignored diagnostics; stopped and corrected.
The Test262 source audit failed on its missing fixture; no Test262 runner or suite was invoked.

## Rejected and next

Generic struct receiver narrowing: zlib +2.03%, typed micro +3.86%, Array micro +6.39%; discarded.
Native evidence: non-null struct input still repeats i31 checks in concrete type tests.
Wasmtime gc.rs translate_ref_test tests the i31 tag for every Any-hierarchy target,
rather than consulting the input type. A Wasmtime lane could improve this with that evidence.
Shared conversion tail: helper 1,936→1,608 bytes, but zlib 137.047→137.337G; discarded.
The structured block-result encoder ignores result signatures; void-block workaround checked and discarded with it.
Final release, full-library checks, full matrix, page/startup memory and Zoo scores are next.
Calls and instructions/call are unavailable from sampling (N/A). Current profiles:
target/runtime-loop-work/arrays-s4-inline-int32/. Fresh top 50 and Zoo scores follow the release build.
