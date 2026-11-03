## tooling-uglify: 2 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 6.77 | Wasm | `get_own_prototype` |
| 4.14 | Wasm | `propertymap_get` |
| 3.89 | Wasm | `strict_equal` |
| 3.60 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 2.46 | Wasm | `fs_call_scalar_flip` |
| 2.44 | Wasm | `is_true` |
| 2.34 | Wasm | `cast_ref_to_i32_bool` |
| 2.30 | Wasm | `fs_function_properties` |
| 2.23 | libc.so.6 | `__memmove_avx512_unaligned_erms` |
| 2.20 | Wasm | `get_value_of_property` |
| 2.02 | Wasm | `fs_get_property_value_walk` |
| 2.02 | Wasm | `fs_read_method_at` |
| 1.91 | Wasm | `get_property_sym` |
| 1.90 | ferroscript | `<regalloc2::ion::data_structures::Env<cranelift::machinst::vcode::VCode<cranelift::isa::x64::lower::isle::generated_code` |
| 1.85 | Wasm | `fs_ordinary_has_instance` |
| 1.79 | Wasm | `instance_of` |
| 1.22 | Wasm | `fs_read_named_property_at` |
| 1.09 | Wasm | `fs_call_scalar_explicit` |
| 1.06 | Wasm | `fs_call_scalar1` |
| 1.03 | Wasm | `fs_read_named_property_miss` |
| 1.03 | Wasm | `fs_scalar_fallback` |
| 0.96 | [unknown] | `0000000000000000` |
| 0.92 | libc.so.6 | `__memcmp_evex_movbe` |
| 0.90 | Wasm | `fs_read_inherited_at` |
| 0.86 | Wasm | `fs_get_property_value_ordinary` |
| 0.78 | Wasm | `get_propertymap` |
| 0.62 | ferroscript | `<std::hash::random::RandomState as core::hash::BuildHasher>::hash_one::<&alloc::string::String>` |
| 0.60 | ferroscript | `<regalloc2::ion::data_structures::Env<cranelift::machinst::vcode::VCode<cranelift::isa::x64::lower::isle::generated_code` |
| 0.59 | Wasm | `fs_call_scalar0` |
| 0.57 | ferroscript | `_rjem_malloc` |

Wasm code: 47.5% of samples; the rest is native code in the host (Wasmtime runtime, libc).
