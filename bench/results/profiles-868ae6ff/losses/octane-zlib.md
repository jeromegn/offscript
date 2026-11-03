## octane-zlib: 1 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 10.39 | Wasm | `fs_number_to_int32` |
| 10.28 | Wasm | `fs_scalar_body_a1-1` |
| 6.69 | Wasm | `fs_typedarray_get_f64_slow` |
| 5.53 | Wasm | `fs_unboxed_fs_bit_or_6` |
| 5.52 | Wasm | `ToNumber` |
| 4.54 | Wasm | `fs_scalar_body_a8-1` |
| 3.76 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 3.73 | Wasm | `fs_box_number` |
| 2.98 | Wasm | `fs_bit_or` |
| 2.85 | Wasm | `fs_element_split_index` |
| 2.44 | Wasm | `fs_typedarray_set_f64_slow` |
| 1.91 | Wasm | `fs_typedarray_index_number` |
| 1.73 | Wasm | `fs_set_numeric_number` |
| 1.50 | Wasm | `fs_unboxed_fs_bit_or_2` |
| 1.49 | Wasm | `fs_scalar_body_a6-1` |
| 1.45 | ferroscript | `<regalloc2::ion::data_structures::Env<cranelift::machinst::vcode::VCode<cranelift::isa::pulley_shared::inst::InstAndKind` |
| 1.43 | Wasm | `fs_set_numeric_index` |
| 1.33 | Wasm | `add` |
| 1.31 | Wasm | `cast_ref_to_i32_bool` |
| 1.05 | Wasm | `fs_pair_add_ns_value` |
| 1.01 | Wasm | `fs_scalar_body_bc-1` |
| 0.99 | Wasm | `fs_get_numeric_index` |
| 0.89 | ferroscript | `<hashbrown::map::HashMap<regalloc2::ion::data_structures::LiveBundleIndex, (), core::hash::BuildHasherDefault<rustc_hash` |
| 0.80 | ferroscript | `<wasmtime::runtime::type_registry::RegisteredType>::try_root` |
| 0.80 | ferroscript | `<alloc::collections::btree::map::BTreeMap<regalloc2::ion::data_structures::LiveRangeKey, regalloc2::ion::data_structures` |
| 0.80 | Wasm | `get_property_or_array_value` |
| 0.72 | Wasm | `fs_bit_ushr` |
| 0.72 | libc.so.6 | `__memmove_avx512_unaligned_erms` |
| 0.67 | Wasm | `fs_scalar_body_a3-1` |
| 0.66 | ferroscript | `<wasmtime::runtime::type_registry::RegisteredType as core::ops::drop::Drop>::drop` |

Wasm code: 74.9% of samples; the rest is native code in the host (Wasmtime runtime, libc).
