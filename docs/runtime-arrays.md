# Runtime arrays lane

## Scope and method

Typed arrays, numeric indexed reads/writes and ordinary Array elements only.
Merge conflict resolved in 7a1d4421: preserve split reads and trunk fused int32 reads.
Previous six commits reduced the pre-merge matrix 281.2382→270.3922G (-3.86%).
Current session baseline includes trunk changes: 267.019425G. Compare adjacent
session snapshots to isolate this lane; frozen main 9ac4339f is the historical baseline.

Runtime-loop builds use agent-cargo; runtime and units are primed untimed. Twenty
fixed-work workloads run concurrently on CPUs 20–29 without a timing lock. Exact
instructions come from perf stat; helper self counts are sampled estimates, not
call counts. No Test262 invoked. All scratch and artifacts stay under target/.

## Current session changes

| Change | Before G | After G | Isolated change | Native evidence |
| --- | ---: | ---: | ---: | --- |
| Reuse cast/index paths in fused int32 reads (8a1ede65) | 267.019425 | 264.939894 | -0.779% | reader 2,200→1,584 bytes (-28%) |
| Boxed numeric-index reads (911261d2) | 264.939894 | 264.808259 | -0.050% | getter 3,544→2,608 bytes (-26%) |
| Signed fused integer-view indices | 264.808259 | 262.734047 | -0.783% | reader 1,584→1,536 bytes |

Fused int32 and split reads now share cast branches and exact signed Array-index
validation. The int32 producer retains direct linear integer loads and the original
bitwise fallback for other values, BigInt errors and observable coercions. No new
allocation, copy, cache, root or retained payload; the win removes repeated tests.

## Exact fixed-work matrix

| Workload | Frozen main G | Merged before G | Current G | Isolated change |
| --- | ---: | ---: | ---: | ---: |
| box2d | 2.0382 | 1.9665 | 1.9644 | -0.108% |
| code-load | 5.4686 | 5.7522 | 5.7537 | +0.025% |
| crypto | 1.2421 | 1.1355 | 1.1352 | -0.022% |
| deltablue | 1.4908 | 1.4818 | 1.4818 | -0.002% |
| earley-boyer | 1.1711 | 1.1683 | 1.1675 | -0.068% |
| gbemu | 10.1140 | 9.6576 | 9.6543 | -0.034% |
| mandreel | 66.9875 | 61.8774 | 61.8332 | -0.071% |
| navier-stokes | 2.2450 | 2.0285 | 2.0271 | -0.067% |
| pdfjs | 3.8936 | 3.9680 | 3.9619 | -0.155% |
| raytrace | 1.5762 | 1.5371 | 1.5367 | -0.027% |
| regexp | 4.4444 | 4.4663 | 4.4609 | -0.122% |
| richards | 1.2903 | 1.2215 | 1.2215 | -0.000% |
| splay | 4.2929 | 4.0241 | 4.0240 | -0.000% |
| typescript | 17.6907 | 17.7470 | 17.7432 | -0.021% |
| zlib | 195.4591 | 147.5369 | 143.3141 | -2.862% |
| plb-binarytrees | 0.2485 | 0.1753 | 0.1753 | +0.004% |
| plb-nbody | 0.5071 | 0.4257 | 0.4244 | -0.316% |
| plb-spectral-norm | 0.7600 | 0.3845 | 0.3844 | -0.001% |
| page | 0.2702 | 0.4384 | 0.4436 | +1.188% |
| startup | 0.0372 | 0.0267 | 0.0267 | -0.003% |

## Current helper profile

Calls and instructions/call are unavailable from instruction sampling (N/A).
Full reports: target/runtime-loop-work/arrays-merged/report.md and
target/runtime-loop-work/arrays-int32-signed/report.md.

| Helper | Guest share | Estimated instructions |
| --- | ---: | ---: |
| fs_get_numeric_index  |  5.84%  |  13,606,718,549 |
| get_variable  |  5.53%  |  12,896,301,334 |
| fs_bit_or  |  4.14%  |  9,657,847,572 |
| fs_typedarray_get_f64_fast  |  3.84%  |  8,948,369,826 |
| fs_box_number  |  3.39%  |  7,910,299,633 |
| fs_typedarray_set_f64_fast  |  3.01%  |  7,018,774,137 |
| get_property_or_array_value  |  2.92%  |  6,817,951,657 |
| fs_read_named_property_at  |  2.49%  |  5,813,123,749 |
| fs_set_numeric_index  |  2.19%  |  5,108,559,403 |
| fs_call_scalar_split  |  2.01%  |  4,686,658,634 |
| add  |  1.98%  |  4,627,058,500 |
| fs_set_numeric_number  |  1.94%  |  4,519,120,794 |
| fs_element_split_index  |  1.69%  |  3,949,887,255 |
| cast_ref_to_i32_bool  |  1.23%  |  2,862,934,007 |
| set_property_value_at  |  1.16%  |  2,705,563,221 |
| fs_pair_add_rn_split  |  1.07%  |  2,494,306,323 |
| fs_lazy_value  |  0.90%  |  2,093,752,084 |
| fs_bit_shl  |  0.85%  |  1,980,913,961 |
| fs_read_method_at  |  0.65%  |  1,512,786,474 |
| fs_bit_ushr  |  0.64%  |  1,489,748,321 |
| fs_property_split_at  |  0.61%  |  1,414,546,967 |
| IsLessThan  |  0.56%  |  1,315,279,406 |
| fs_string_write  |  0.54%  |  1,257,666,260 |
| set_property_or_array_value  |  0.45%  |  1,052,156,570 |
| fs_is_uint8array  |  0.44%  |  1,030,359,294 |
| fs_pair_add_ln_split  |  0.42%  |  980,933,280 |
| fs_pair_add_rr_split  |  0.38%  |  896,418,611 |
| loose_equal  |  0.37%  |  855,845,867 |
| fs_call_scalar0  |  0.36%  |  850,436,684 |
| fs_read_named_property_miss  |  0.35%  |  820,529,224 |
| ToPrimitive  |  0.35%  |  820,009,463 |
| set_property_value_miss  |  0.35%  |  806,547,291 |
| fs_bit_and  |  0.34%  |  785,139,653 |
| fs_lazy_box  |  0.34%  |  781,277,605 |
| fs_pair_add_ns_split  |  0.33%  |  779,949,431 |
| fs_pair_local_box  |  0.30%  |  702,254,469 |
| ToNumber  |  0.30%  |  688,026,853 |
| fs_bitwise  |  0.27%  |  619,987,099 |
| fs_call_scalar3  |  0.25%  |  592,141,702 |
| fs_call_scalar1  |  0.24%  |  557,078,202 |
| fs_pair_add_nr_split  |  0.23%  |  527,118,042 |
| fs_call_scalar  |  0.21%  |  489,661,953 |
| fs_call_scalar2  |  0.20%  |  468,253,262 |
| is_null_or_undefined  |  0.20%  |  458,919,096 |
| ToNumeric  |  0.19%  |  431,920,724 |
| fs_pair_mul_rr_split  |  0.18%  |  428,232,414 |
| is_primitive  |  0.17%  |  400,481,267 |
| sub  |  0.17%  |  398,888,277 |
| fs_compact_append  |  0.16%  |  373,593,298 |

## Validation and remaining work

CLI default element-int32 regression passes, including added extreme-index,
prototype and mixed boxed-Array cases. Threshold-2 corpus: six
cases, zero failures (element-int32, element-read-arithmetic, typedarray-element-paths).
Boxed-reader encode-checked threshold-2 corpus: eight cases, zero failures.
Standalone default/unoptimized regressions also cover the new boxed-reader cases.
Signed-path regressions: eight variants passed. Full Rust library: 467 passed,
22 ignored. Final encode-checked threshold-2 and independent-inf corpora: twelve
cases each, zero failures. Release/memory/preparation checks pending final batch.

Boxed-reader micro (3 ready-runtime/unit reps, CPU 26): 724.471→706.467M
instructions (-2.49%). Page counts are bimodal for both builds (439.1–444.3M);
the single matrix +1.1% is not isolated evidence of a page regression.

Next targets: large linear typed stores and boxed Array stores. Boxing/conversion self
cost belongs to runtime-perf; no changes there. Small-script RSS differences below
3 MB are host noise. Instruction wins do not establish lower resident memory.
