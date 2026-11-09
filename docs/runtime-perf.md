# Numeric runtime performance

Current isolated matrix: **245.554592 -> 245.003359G instructions (-0.2245%)** across 20 fixed workloads. Runtime native text stays **8,568,832 B**.
Source baseline: 651d9376. Its runtime Wasm/native text matches the prior session byte for byte. All runtimes and units are primed before counters; CPUs 20–29 on a shared host.

| Step | Isolated matrix | Evidence |
| --- | ---: | --- |
| Reuse unchanged Number for nonzero bitwise OR | -0.0210% | zlib -0.055%; TypeScript +0.133% |
| Decode ToNumber immediate payload once | -0.2035% | zlib -0.360%; Box2D -0.238%; 117 fewer native bytes |
| Rejected: integer-first OR reuse test | +0.1163% | common micros 4–7 instructions worse; reverted |
| Rejected: single-dispatch primitive addition | +0.0744% | Number/string micro saves 57/op; zlib +0.133%; reverted |
| Rejected: direct cast guards for four other bitwise helpers | -0.0022% | identical hot native bodies and flat micros; reverted |

Five-run repeats: zlib -76.25M instructions (-0.0582%); TypeScript +24.63M (+0.1332%); Mandreel -1.16M (-0.0021%). Page repeats vary with cache/priming; no page win claimed.
Micro kernels, setup subtracted: unchanged nonzero OR saves 34 instructions/op; changed and fractional results cost 2/op; OR-zero saves 1/op; wrapper fallback saves about 2/op. Native fs_bit_or shrinks 2 instruction slots.

Six focused conversion whole-module JS variants pass, including the new immediate/wrapper/error regression; four bitwise variants pass. Conversion encode-checked threshold-2 corpus: six variants, 58 interpreter entries, 14 compilations, zero failures. Encode-checked threshold-2 corpus: four variants, 32 interpreter entries, zero failures (warm compiled-unit cache). Independent inf corpus: four variants, zero failures. No Test262 run.
A misplaced Rust filter also ran unrelated ignored diagnostics and failed nine missing-input probes; corrected exact selections pass.

ToNumber micros: false saves 47 instructions/op, true 72, null 19, strings 77, wrappers 81; Number costs 1, undefined 2. No new per-operation allocation, copy, conversion, root, cache, queue, or host crossing. Successful reuse avoids boxing an immutable primitive; changed values still box normally. Allocation and resident-memory effects have not yet been quantified. Signed zero and fractional truncation still use exact IEEE comparisons.

## Top 50 runtime helpers, OR milestone profile

Self instructions are sampled; inlining affects attribution. Updated call counts follow with final release validation. Indexed/typed-array helpers belong to runtime-arrays; named/scope/call helpers to runtime-props.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_get_numeric_index | 8.04% | 17,206,302,427 | N/A | N/A |
| fs_element_int32_index | 6.93% | 14,820,460,891 | N/A | N/A |
| get_variable | 5.80% | 12,410,079,065 | N/A | N/A |
| fs_box_number | 4.25% | 9,101,998,663 | N/A | N/A |
| fs_bit_or | 3.26% | 6,973,979,174 | N/A | N/A |
| fs_read_named_property_at | 2.94% | 6,291,339,628 | N/A | N/A |
| get_property_or_array_value | 2.92% | 6,245,185,188 | N/A | N/A |
| fs_typedarray_set_f64_fast | 2.83% | 6,049,540,874 | N/A | N/A |
| add | 2.41% | 5,150,232,014 | N/A | N/A |
| cast_ref_to_i32_bool | 2.38% | 5,088,717,115 | N/A | N/A |
| fs_pair_add_rn_split | 2.20% | 4,711,106,528 | N/A | N/A |
| fs_set_numeric_number | 2.17% | 4,647,827,772 | N/A | N/A |
| fs_element_split_index | 2.03% | 4,351,221,558 | N/A | N/A |
| fs_set_numeric_index | 1.72% | 3,676,151,362 | N/A | N/A |
| fs_typedarray_get_f64_fast | 1.33% | 2,854,893,271 | N/A | N/A |
| set_property_value_at | 1.07% | 2,283,464,358 | N/A | N/A |
| fs_is_uint8array | 0.78% | 1,663,095,978 | N/A | N/A |
| fs_call_scalar1_split | 0.73% | 1,556,303,963 | N/A | N/A |
| fs_lazy_value | 0.72% | 1,542,997,188 | N/A | N/A |
| fs_read_method_at | 0.70% | 1,502,183,528 | N/A | N/A |
| fs_property_split_at | 0.61% | 1,302,073,687 | N/A | N/A |
| fs_bit_shl | 0.58% | 1,245,576,191 | N/A | N/A |
| fs_string_write | 0.56% | 1,192,662,384 | N/A | N/A |
| loose_equal | 0.56% | 1,192,127,066 | N/A | N/A |
| fs_pair_add_ln_split | 0.53% | 1,144,650,057 | N/A | N/A |
| fs_pair_add_rr_split | 0.51% | 1,085,126,889 | N/A | N/A |
| set_property_or_array_value | 0.51% | 1,083,354,494 | N/A | N/A |
| fs_call_scalar0 | 0.45% | 973,615,721 | N/A | N/A |
| fs_bitwise | 0.42% | 890,213,511 | N/A | N/A |
| fs_call_scalar1 | 0.38% | 821,254,367 | N/A | N/A |
| set_property_value_miss | 0.37% | 799,732,661 | N/A | N/A |
| fs_read_named_property_miss | 0.36% | 777,504,204 | N/A | N/A |
| fs_call_scalar3 | 0.36% | 766,208,203 | N/A | N/A |
| fs_lazy_box | 0.34% | 735,018,767 | N/A | N/A |
| fs_bit_ushr | 0.34% | 730,043,687 | N/A | N/A |
| is_null_or_undefined | 0.31% | 666,194,975 | N/A | N/A |
| fs_bit_and | 0.31% | 663,395,453 | N/A | N/A |
| fs_pair_add_nr_split | 0.31% | 658,249,997 | N/A | N/A |
| fs_pair_local_box | 0.28% | 599,364,329 | N/A | N/A |
| sub | 0.27% | 588,305,192 | N/A | N/A |
| ToNumeric | 0.27% | 576,470,331 | N/A | N/A |
| fs_pair_add_ns_split | 0.25% | 543,097,660 | N/A | N/A |
| fs_scalar_fallback | 0.24% | 502,966,450 | N/A | N/A |
| ToNumber | 0.22% | 461,420,301 | N/A | N/A |
| fs_compact_append | 0.19% | 406,610,819 | N/A | N/A |
| fs_call_scalar | 0.18% | 391,111,880 | N/A | N/A |
| less_than | 0.18% | 384,905,409 | N/A | N/A |
| ToPrimitive | 0.17% | 368,231,521 | N/A | N/A |
| fs_new_literal | 0.16% | 351,065,683 | N/A | N/A |
| propertymap_get | 0.14% | 309,811,445 | N/A | N/A |

## Fixed workloads

| Workload | Baseline G | Current G | Isolated delta |
| --- | ---: | ---: | ---: |
| box2d | 1.8997 | 1.8951 | -0.241% |
| code-load | 5.7691 | 5.7585 | -0.184% |
| crypto | 0.9226 | 0.9226 | +0.001% |
| deltablue | 1.4600 | 1.4600 | -0.000% |
| earley-boyer | 1.2296 | 1.2296 | -0.001% |
| gbemu | 9.1171 | 9.1166 | -0.005% |
| mandreel | 56.4232 | 56.4089 | -0.025% |
| navier-stokes | 1.9238 | 1.9238 | -0.000% |
| pdfjs | 3.8890 | 3.8886 | -0.011% |
| raytrace | 1.4724 | 1.4724 | +0.001% |
| regexp | 4.4150 | 4.4150 | +0.000% |
| richards | 1.1987 | 1.1991 | +0.036% |
| splay | 4.9802 | 4.9808 | +0.012% |
| typescript | 18.4863 | 18.5106 | +0.132% |
| zlib | 130.9879 | 130.4450 | -0.414% |
| plb-binarytrees | 0.1577 | 0.1577 | +0.002% |
| plb-nbody | 0.3998 | 0.3999 | +0.001% |
| plb-spectral-norm | 0.3451 | 0.3451 | +0.000% |
| page | 0.4505 | 0.4471 | -0.738% |
| startup | 0.0269 | 0.0269 | +0.001% |

The runtime-loop/release code-equivalence check from the previous session remains valid for the byte-identical baseline. Release, current call counters, page memory, preparation, startup and Zoo scores will be refreshed after this numeric batch.
Receipts: `target/runtime-loop-work/numbers8-*`. No merge/rebase/push.
