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
| Reuse cast/index paths in fused int32 reads | 267.019425 | 264.939894 | -0.779% | reader 2,200→1,584 bytes (-28%) |

Fused int32 and split reads now share cast branches and exact signed Array-index
validation. The int32 producer retains direct linear integer loads and the original
bitwise fallback for other values, BigInt errors and observable coercions. No new
allocation, copy, cache, root or retained payload; the win removes repeated tests.

## Exact fixed-work matrix

| Workload | Frozen main G | Merged before G | Current G | Isolated change |
| --- | ---: | ---: | ---: | ---: |
| box2d | 2.0382 | 1.9665 | 1.9665 | +0.000% |
| code-load | 5.4686 | 5.7522 | 5.7649 | +0.220% |
| crypto | 1.2421 | 1.1355 | 1.1353 | -0.016% |
| deltablue | 1.4908 | 1.4818 | 1.4818 | +0.001% |
| earley-boyer | 1.1711 | 1.1683 | 1.1683 | +0.002% |
| gbemu | 10.1140 | 9.6576 | 9.6581 | +0.005% |
| mandreel | 66.9875 | 61.8774 | 61.8774 | -0.000% |
| navier-stokes | 2.2450 | 2.0285 | 2.0285 | +0.000% |
| pdfjs | 3.8936 | 3.9680 | 3.9681 | +0.000% |
| raytrace | 1.5762 | 1.5371 | 1.5371 | +0.000% |
| regexp | 4.4444 | 4.4663 | 4.4664 | +0.000% |
| richards | 1.2903 | 1.2215 | 1.2215 | -0.000% |
| splay | 4.2929 | 4.0241 | 4.0240 | -0.000% |
| typescript | 17.6907 | 17.7470 | 17.7470 | +0.000% |
| zlib | 195.4591 | 147.5369 | 145.4433 | -1.419% |
| plb-binarytrees | 0.2485 | 0.1753 | 0.1753 | +0.006% |
| plb-nbody | 0.5071 | 0.4257 | 0.4257 | +0.002% |
| plb-spectral-norm | 0.7600 | 0.3845 | 0.3845 | +0.001% |
| page | 0.2702 | 0.4384 | 0.4393 | +0.208% |
| startup | 0.0372 | 0.0267 | 0.0268 | +0.119% |

## Helper profile before this session’s optimization

Calls and instructions/call are unavailable from instruction sampling (N/A).
Full reports: target/runtime-loop-work/arrays-merged/report.md and
target/runtime-loop-work/arrays-int32-casts/report.md.

| Helper | Guest share | Estimated instructions |
| --- | ---: | ---: |
| fs_get_numeric_index  |  6.29%  |  14,931,254,945 |
| get_variable  |  5.23%  |  12,423,961,669 |
| fs_bit_or  |  4.68%  |  11,097,986,144 |
| fs_typedarray_get_f64_fast  |  3.89%  |  9,231,339,514 |
| fs_typedarray_set_f64_fast  |  3.12%  |  7,403,656,992 |
| get_property_or_array_value  |  2.89%  |  6,863,755,221 |
| fs_read_named_property_at  |  2.85%  |  6,764,332,772 |
| fs_box_number  |  2.82%  |  6,704,495,353 |
| fs_call_scalar_split  |  2.38%  |  5,652,522,905 |
| fs_set_numeric_index  |  2.03%  |  4,818,611,507 |
| fs_element_split_index  |  1.98%  |  4,688,481,256 |
| fs_set_numeric_number  |  1.58%  |  3,757,297,405 |
| cast_ref_to_i32_bool  |  1.39%  |  3,307,987,656 |
| add  |  1.37%  |  3,241,537,883 |
| fs_lazy_value  |  1.03%  |  2,453,462,226 |
| fs_pair_add_rn_split  |  1.03%  |  2,445,738,491 |
| set_property_value_at  |  0.99%  |  2,349,799,337 |
| fs_read_method_at  |  0.69%  |  1,635,347,448 |
| fs_pair_add_ln_split  |  0.66%  |  1,557,265,291 |
| fs_pair_add_ns_split  |  0.63%  |  1,499,901,260 |
| fs_bit_ushr  |  0.56%  |  1,327,478,499 |
| fs_string_write  |  0.56%  |  1,318,450,241 |
| fs_property_split_at  |  0.54%  |  1,271,780,872 |
| fs_bit_shl  |  0.53%  |  1,251,306,325 |
| is_null_or_undefined  |  0.50%  |  1,185,941,504 |
| loose_equal  |  0.47%  |  1,117,347,409 |
| set_property_or_array_value  |  0.43%  |  1,022,550,473 |
| IsLessThan  |  0.36%  |  852,327,238 |
| fs_pair_local_box  |  0.35%  |  839,607,004 |
| ToNumeric  |  0.35%  |  821,627,135 |
| fs_call_scalar1  |  0.34%  |  814,230,924 |
| fs_bitwise  |  0.34%  |  811,181,098 |
| fs_lazy_box  |  0.33%  |  771,728,316 |
| set_property_value_miss  |  0.32%  |  763,379,099 |
| fs_bit_and  |  0.29%  |  686,643,606 |
| fs_call_scalar0  |  0.29%  |  680,581,871 |
| ToNumber  |  0.27%  |  639,714,440 |
| fs_read_named_property_miss  |  0.25%  |  602,357,080 |
| fs_pair_add_rr_split  |  0.25%  |  600,039,021 |
| is_false  |  0.24%  |  570,823,954 |
| is_primitive  |  0.24%  |  564,484,392 |
| fs_is_uint8array  |  0.23%  |  541,736,787 |
| sub  |  0.22%  |  521,749,249 |
| fs_bit_shr  |  0.22%  |  512,238,416 |
| ToPrimitive  |  0.21%  |  486,794,218 |
| fs_get_property_value_walk  |  0.19%  |  450,345,398 |
| fs_call_scalar  |  0.19%  |  439,968,906 |
| fs_call_scalar2  |  0.18%  |  426,923,333 |
| fs_pair_add_sn_split  |  0.17%  |  411,147,864 |

## Validation and remaining work

CLI default element-int32 regression passes, including added extreme-index,
prototype and mixed boxed-Array cases. Threshold-2 encode-checked corpus: six
cases, zero failures (element-int32, element-read-arithmetic, typedarray-element-paths).
Standalone default/unoptimized regressions are still running through shared slots.
Release equivalence, page/private memory/start-up and preparation probes will be
rerun for the final batch. Prior session established loop/release native equivalence.

Next targets: fs_get_numeric_index and boxed Array stores. Boxing/conversion self
cost belongs to runtime-perf; no changes there. Small-script RSS differences below
3 MB are host noise. Instruction wins do not establish lower resident memory.
