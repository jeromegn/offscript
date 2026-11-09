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
| Boxed numeric-index reads | 264.939894 | 264.808259 | -0.050% | getter 3,544→2,608 bytes (-26%) |

Fused int32 and split reads now share cast branches and exact signed Array-index
validation. The int32 producer retains direct linear integer loads and the original
bitwise fallback for other values, BigInt errors and observable coercions. No new
allocation, copy, cache, root or retained payload; the win removes repeated tests.

## Exact fixed-work matrix

| Workload | Frozen main G | Merged before G | Current G | Isolated change |
| --- | ---: | ---: | ---: | ---: |
| box2d | 2.0382 | 1.9665 | 1.9644 | -0.109% |
| code-load | 5.4686 | 5.7522 | 5.7649 | +0.221% |
| crypto | 1.2421 | 1.1355 | 1.1353 | -0.019% |
| deltablue | 1.4908 | 1.4818 | 1.4818 | -0.002% |
| earley-boyer | 1.1711 | 1.1683 | 1.1675 | -0.069% |
| gbemu | 10.1140 | 9.6576 | 9.6545 | -0.032% |
| mandreel | 66.9875 | 61.8774 | 61.8332 | -0.071% |
| navier-stokes | 2.2450 | 2.0285 | 2.0271 | -0.067% |
| pdfjs | 3.8936 | 3.9680 | 3.9619 | -0.156% |
| raytrace | 1.5762 | 1.5371 | 1.5367 | -0.027% |
| regexp | 4.4444 | 4.4663 | 4.4609 | -0.122% |
| richards | 1.2903 | 1.2215 | 1.2215 | -0.000% |
| splay | 4.2929 | 4.0241 | 4.0241 | -0.000% |
| typescript | 17.6907 | 17.7470 | 17.7431 | -0.022% |
| zlib | 195.4591 | 147.5369 | 145.3764 | -1.464% |
| plb-binarytrees | 0.2485 | 0.1753 | 0.1753 | -0.002% |
| plb-nbody | 0.5071 | 0.4257 | 0.4244 | -0.320% |
| plb-spectral-norm | 0.7600 | 0.3845 | 0.3844 | -0.004% |
| page | 0.2702 | 0.4384 | 0.4442 | +1.310% |
| startup | 0.0372 | 0.0267 | 0.0267 | -0.026% |

## Current helper profile

Calls and instructions/call are unavailable from instruction sampling (N/A).
Full reports: target/runtime-loop-work/arrays-merged/report.md and
target/runtime-loop-work/arrays-boxed-read2/report.md.

| Helper | Guest share | Estimated instructions |
| --- | ---: | ---: |
| fs_get_numeric_index  |  6.17%  |  14,546,086,862 |
| get_variable  |  5.41%  |  12,745,354,962 |
| fs_bit_or  |  5.00%  |  11,786,652,979 |
| fs_typedarray_get_f64_fast  |  3.64%  |  8,578,107,735 |
| fs_typedarray_set_f64_fast  |  3.41%  |  8,047,947,530 |
| get_property_or_array_value  |  3.05%  |  7,187,930,377 |
| fs_read_named_property_at  |  2.98%  |  7,015,915,433 |
| fs_box_number  |  2.80%  |  6,598,371,831 |
| fs_call_scalar_split  |  2.30%  |  5,420,194,263 |
| fs_set_numeric_index  |  1.69%  |  3,994,022,705 |
| fs_element_split_index  |  1.66%  |  3,905,233,018 |
| fs_set_numeric_number  |  1.40%  |  3,302,393,536 |
| cast_ref_to_i32_bool  |  1.39%  |  3,265,519,786 |
| add  |  1.31%  |  3,077,719,691 |
| fs_pair_add_rn_split  |  0.97%  |  2,293,108,345 |
| set_property_value_at  |  0.95%  |  2,241,749,335 |
| fs_lazy_value  |  0.85%  |  2,006,504,536 |
| fs_read_method_at  |  0.69%  |  1,631,976,321 |
| fs_bit_ushr  |  0.64%  |  1,504,398,804 |
| fs_bit_shl  |  0.63%  |  1,488,791,104 |
| fs_property_split_at  |  0.56%  |  1,319,315,697 |
| fs_pair_add_ns_split  |  0.53%  |  1,257,076,437 |
| fs_string_write  |  0.48%  |  1,129,334,740 |
| fs_pair_local_box  |  0.47%  |  1,117,448,712 |
| is_null_or_undefined  |  0.46%  |  1,083,873,115 |
| fs_pair_add_ln_split  |  0.44%  |  1,043,253,649 |
| set_property_or_array_value  |  0.44%  |  1,033,525,535 |
| loose_equal  |  0.42%  |  994,234,160 |
| fs_call_scalar0  |  0.42%  |  986,843,535 |
| fs_is_uint8array  |  0.41%  |  973,667,547 |
| fs_bitwise  |  0.38%  |  890,458,937 |
| fs_read_named_property_miss  |  0.37%  |  864,065,105 |
| fs_call_scalar1  |  0.36%  |  855,149,662 |
| IsLessThan  |  0.35%  |  816,124,959 |
| set_property_value_miss  |  0.34%  |  795,351,079 |
| ToNumeric  |  0.30%  |  700,598,750 |
| fs_bit_and  |  0.28%  |  670,915,377 |
| ToNumber  |  0.28%  |  654,206,948 |
| fs_lazy_box  |  0.27%  |  640,486,108 |
| fs_pair_add_rr_split  |  0.25%  |  594,333,673 |
| fs_call_scalar3  |  0.22%  |  519,551,027 |
| fs_bit_shr  |  0.21%  |  489,106,794 |
| sub  |  0.20%  |  478,665,465 |
| ToPrimitive  |  0.18%  |  428,173,881 |
| fs_pair_add_lr_split  |  0.18%  |  427,552,951 |
| fs_pair_add_sn_split  |  0.17%  |  409,394,988 |
| strict_equal  |  0.17%  |  405,482,563 |
| is_false  |  0.15%  |  364,257,799 |
| fs_call_scalar  |  0.15%  |  345,822,155 |

## Validation and remaining work

CLI default element-int32 regression passes, including added extreme-index,
prototype and mixed boxed-Array cases. Threshold-2 corpus: six
cases, zero failures (element-int32, element-read-arithmetic, typedarray-element-paths).
Boxed-reader encode-checked threshold-2 corpus: eight cases, zero failures.
Standalone default/unoptimized regressions also cover the new boxed-reader cases.
Release equivalence, page/private memory/start-up and preparation probes will be
rerun for the final batch. Prior session established loop/release native equivalence.

Boxed-reader micro (3 ready-runtime/unit reps, CPU 26): 724.471→706.467M
instructions (-2.49%). Page counts are bimodal for both builds (439.1–444.3M);
the single matrix +1.1% is not isolated evidence of a page regression.

Next targets: fused integer-view index validation and boxed Array stores. Boxing/conversion self
cost belongs to runtime-perf; no changes there. Small-script RSS differences below
3 MB are host noise. Instruction wins do not establish lower resident memory.
