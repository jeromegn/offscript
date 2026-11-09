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
| Signed fused integer-view indices (fbeb957a) | 264.808259 | 262.734047 | -0.783% | reader 1,584→1,536 bytes |
| Inline large fixed linear stores | 262.734047 | 261.723806 | -0.385% | setter 1,184→2,984 bytes |

Fused int32 and split reads now share cast branches and exact signed Array-index
validation. The int32 producer retains direct linear integer loads and the original
bitwise fallback for other values, BigInt errors and observable coercions. No new
allocation, copy, cache, root or retained payload; the win removes repeated tests.

## Exact fixed-work matrix

| Workload | Frozen main G | Merged before G | Current G | Isolated change |
| --- | ---: | ---: | ---: | ---: |
| box2d | 2.0382 | 1.9665 | 1.9644 | -0.108% |
| code-load | 5.4686 | 5.7522 | 5.7648 | +0.218% |
| crypto | 1.2421 | 1.1355 | 1.1353 | -0.012% |
| deltablue | 1.4908 | 1.4818 | 1.4818 | -0.002% |
| earley-boyer | 1.1711 | 1.1683 | 1.1675 | -0.069% |
| gbemu | 10.1140 | 9.6576 | 9.6494 | -0.085% |
| mandreel | 66.9875 | 61.8774 | 61.6759 | -0.326% |
| navier-stokes | 2.2450 | 2.0285 | 2.0271 | -0.067% |
| pdfjs | 3.8936 | 3.9680 | 3.9625 | -0.140% |
| raytrace | 1.5762 | 1.5371 | 1.5367 | -0.027% |
| regexp | 4.4444 | 4.4663 | 4.4609 | -0.122% |
| richards | 1.2903 | 1.2215 | 1.2215 | -0.000% |
| splay | 4.2929 | 4.0241 | 4.0240 | -0.000% |
| typescript | 17.6907 | 17.7470 | 17.7432 | -0.021% |
| zlib | 195.4591 | 147.5369 | 142.4537 | -3.445% |
| plb-binarytrees | 0.2485 | 0.1753 | 0.1753 | +0.002% |
| plb-nbody | 0.5071 | 0.4257 | 0.4244 | -0.320% |
| plb-spectral-norm | 0.7600 | 0.3845 | 0.3845 | -0.001% |
| page | 0.2702 | 0.4384 | 0.4443 | +1.331% |
| startup | 0.0372 | 0.0267 | 0.0267 | -0.025% |

## Current helper profile

Calls and instructions/call are unavailable from instruction sampling (N/A).
Full reports: target/runtime-loop-work/arrays-merged/report.md and
target/runtime-loop-work/arrays-linear-store/report.md.

| Helper | Guest share | Estimated instructions |
| --- | ---: | ---: |
| fs_get_numeric_index  |  6.95%  |  16,142,183,680 |
| get_variable  |  4.66%  |  10,818,387,977 |
| fs_bit_or  |  4.44%  |  10,300,716,816 |
| fs_typedarray_get_f64_fast  |  4.27%  |  9,908,043,916 |
| get_property_or_array_value  |  3.23%  |  7,505,901,722 |
| fs_read_named_property_at  |  2.93%  |  6,804,552,834 |
| fs_box_number  |  2.90%  |  6,738,268,365 |
| fs_typedarray_set_f64_fast  |  2.48%  |  5,768,243,819 |
| fs_set_numeric_index  |  2.33%  |  5,403,593,375 |
| fs_set_numeric_number  |  2.13%  |  4,956,743,697 |
| fs_element_split_index  |  1.97%  |  4,566,013,533 |
| fs_call_scalar_split  |  1.87%  |  4,338,981,796 |
| add  |  1.82%  |  4,234,567,284 |
| cast_ref_to_i32_bool  |  1.16%  |  2,700,892,411 |
| set_property_value_at  |  0.95%  |  2,210,065,185 |
| fs_pair_add_rn_split  |  0.92%  |  2,136,107,487 |
| fs_lazy_value  |  0.82%  |  1,906,097,962 |
| fs_bit_shl  |  0.75%  |  1,739,461,109 |
| fs_bit_ushr  |  0.63%  |  1,471,842,161 |
| fs_read_method_at  |  0.63%  |  1,471,389,604 |
| fs_property_split_at  |  0.54%  |  1,243,333,455 |
| fs_string_write  |  0.53%  |  1,241,063,951 |
| set_property_or_array_value  |  0.47%  |  1,094,572,275 |
| IsLessThan  |  0.47%  |  1,087,493,505 |
| fs_pair_add_ns_split  |  0.46%  |  1,057,176,918 |
| fs_call_scalar0  |  0.43%  |  987,453,259 |
| fs_is_uint8array  |  0.42%  |  977,480,286 |
| loose_equal  |  0.41%  |  945,043,550 |
| fs_pair_local_box  |  0.40%  |  926,497,988 |
| fs_pair_add_rr_split  |  0.38%  |  870,844,462 |
| set_property_value_miss  |  0.35%  |  822,267,143 |
| is_null_or_undefined  |  0.33%  |  759,204,668 |
| fs_bitwise  |  0.32%  |  746,210,532 |
| fs_read_named_property_miss  |  0.31%  |  728,418,742 |
| ToNumeric  |  0.30%  |  700,510,496 |
| fs_pair_add_ln_split  |  0.29%  |  675,106,692 |
| fs_bit_and  |  0.28%  |  657,366,657 |
| ToNumber  |  0.28%  |  657,112,133 |
| fs_call_scalar1  |  0.28%  |  657,103,475 |
| ToPrimitive  |  0.28%  |  640,369,791 |
| sub  |  0.26%  |  605,417,759 |
| strict_equal  |  0.22%  |  509,519,430 |
| fs_call_scalar3  |  0.22%  |  506,037,080 |
| is_primitive  |  0.21%  |  486,194,714 |
| fs_call_scalar  |  0.21%  |  483,645,676 |
| fs_compact_append  |  0.20%  |  466,961,027 |
| fs_lazy_box  |  0.19%  |  432,631,973 |
| fs_pair_add_nr_split  |  0.18%  |  426,095,718 |
| fs_bit_shr  |  0.17%  |  397,559,610 |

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

Large-store micro (3 ready-runtime/unit reps, CPU 26): 477.983→464.986M
instructions (-2.72%); ordinary numeric Array stores 267.981→267.979M (-0.001%).
Standalone store regressions: ten variants passed; encode-checked threshold-2
store corpus: ten cases passed. The 1.8 KB setter growth adds no data allocation.

Next targets: boxed Array stores and remaining typed dispatch. Boxing/conversion self
cost belongs to runtime-perf; no changes there. Small-script RSS differences below
3 MB are host noise. Instruction wins do not establish lower resident memory.
