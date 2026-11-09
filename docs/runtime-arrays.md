# Runtime arrays lane

Session baseline 5ba63d1a; earlier lane optimizations remain. Fixed work, ready runtime/unit caches,
CPUs 20–29, perf stat instructions:u. All scratch is under target/. No Test262 suite execution.

## Stable changes

| Change | Before G | After G | Change | Native int32 index bytes |
| --- | ---: | ---: | ---: | ---: |
| Inline common ToInt32 in fused indexed reads | 252.406025 | 252.115103 | -0.115% | 1,536→1,936 |

Array integer-read micro, three reps: 87.684→84.483M instructions (-3.65%).
Large Int32 typed-read micro: 103.309→103.305M (flat). zlib -0.212%.
NaN, infinities and magnitudes >= 2^63 retain the imported modulo helper.
No guest allocations, copies, caches, roots, backing layouts or lifetime changes.
Distributed core native .text, cwasm and Wasm are byte-identical; unit helper code grows 400 bytes.

## Fixed-work matrix

Matching runtime-loop host profiles; the release-vs-main check follows after the batch.

| Workload | Before G | Current G | Change |
| --- | ---: | ---: | ---: |
| box2d | 1.927761 | 1.927757 | -0.000% |
| code-load | 5.754981 | 5.755510 | +0.009% |
| crypto | 1.103259 | 1.103111 | -0.013% |
| deltablue | 1.455702 | 1.455703 | +0.000% |
| earley-boyer | 1.153391 | 1.153392 | +0.000% |
| gbemu | 9.465476 | 9.465562 | +0.001% |
| mandreel | 58.211664 | 58.211642 | -0.000% |
| navier-stokes | 1.983498 | 1.983497 | -0.000% |
| pdfjs | 3.860644 | 3.860652 | +0.000% |
| raytrace | 1.502933 | 1.502921 | -0.001% |
| regexp | 4.425154 | 4.425150 | -0.000% |
| richards | 1.202724 | 1.202724 | -0.000% |
| splay | 4.009895 | 4.009899 | +0.000% |
| typescript | 17.578180 | 17.578156 | -0.000% |
| zlib | 137.337941 | 137.046681 | -0.212% |
| plb-binarytrees | 0.172988 | 0.172984 | -0.002% |
| plb-nbody | 0.413880 | 0.413878 | -0.001% |
| plb-spectral-norm | 0.375555 | 0.375551 | -0.001% |
| page | 0.443656 | 0.443600 | -0.013% |
| startup | 0.026742 | 0.026734 | -0.029% |

Page is bimodal at 438.5/443.6M in both builds. Five-rep medians: 443.656→443.600M.
Warm-unit startup five-rep medians are flat (~26.7M). No page/startup RSS win claimed.

## Checks

Default/unoptimized whole-module element selection: 16 passed.
New conversion boundaries plus existing element-int32: four default/unoptimized executions passed.
Encode-checked threshold-2 corpus queued behind the shared build pool.
A misplaced Rust filter started unrelated ignored diagnostics; stopped and corrected.
The Test262 source audit failed on its missing fixture; no Test262 runner or suite was invoked.

## Rejected and next

Generic struct receiver narrowing: zlib +2.03%, typed micro +3.86%, Array micro +6.39%; discarded.
Native evidence: non-null struct input still repeats i31 checks in concrete type tests.
Wasmtime gc.rs translate_ref_test tests the i31 tag for every Any-hierarchy target,
rather than consulting the input type. A Wasmtime lane could improve this with that evidence.
Next: share the inline conversion tail, then fuse integer kind/storage dispatch.
Calls and instructions/call are unavailable from sampling (N/A). Current profiles:
target/runtime-loop-work/arrays-s4-inline-int32/. Fresh top 50 and Zoo scores follow the release build.
