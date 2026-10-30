## tooling-uglify: 2 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 7.73 | Wasm | `fs_call_scalar_explicit` |
| 6.39 | Wasm | `propertymap_get` |
| 5.52 | Wasm | `get_own_prototype` |
| 4.81 | Wasm | `fs_get_property_value_walk` |
| 4.21 | Wasm | `strict_equal` |
| 2.59 | libc.so.6 | `__memmove_avx512_unaligned_erms` |
| 2.33 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 2.28 | Wasm | `get_property_sym` |
| 1.81 | Wasm | `get_value_of_property` |
| 1.74 | Wasm | `fs_proxy_record` |
| 1.53 | Wasm | `fs_function_properties` |
| 1.52 | Wasm | `get_propertymap` |
| 1.32 | Wasm | `get_own_property` |
| 1.26 | Wasm | `fs_get_property_value_ordinary` |
| 1.12 | Wasm | `variablemap_get` |
| 1.08 | Wasm | `cast_ref_to_i32_bool` |
| 0.97 | Wasm | `fs_ordinary_has_instance` |
| 0.92 | Wasm | `instance_of` |
| 0.88 | libc.so.6 | `__memcmp_evex_movbe` |
| 0.86 | ferroscript | `<regalloc2::ion::data_structures::Env<cranelift::machinst::vcode::VCode<cranelift::isa::x64::lower::isle::generated_code` |
| 0.82 | ferroscript | `_rjem_sdallocx` |
| 0.78 | Wasm | `is_true` |
| 0.74 | Wasm | `fs_scope_read` |
| 0.73 | ferroscript | `_rjem_malloc` |
| 0.72 | ferroscript | `_rjem_je_arena_ptr_array_flush` |
| 0.69 | Wasm | `fs_read_named_property_slow` |
| 0.62 | Wasm | `is_object` |
| 0.59 | Wasm | `fs_read_named_property` |
| 0.57 | Wasm | `fs_get_call_property` |
| 0.57 | Wasm | `push-1` |
| 0.51 | Wasm | `fs_scalar_fallback` |
| 0.47 | Wasm | `get_variable_slow` |
| 0.47 | ferroscript | `<alloc::vec::Vec<(core::option::Option<alloc::string::String>, tarnik_ast::WasmType)> as core::clone::Clone>::clone` |
| 0.43 | ferroscript | `<cranelift::egraph::EgraphPass>::run` |
| 0.42 | Wasm | `fs_call_scalar1` |
| 0.41 | Wasm | `get_variable` |
| 0.41 | Wasm | `fs_find_static_string` |
| 0.39 | Wasm | `fs_string_code` |
| 0.39 | Wasm | `fs_scalar_body_pop-1` |
| 0.39 | ferroscript | `<regalloc2::ion::data_structures::Env<cranelift::machinst::vcode::VCode<cranelift::isa::x64::lower::isle::generated_code` |

Wasm code: 56.3% of samples; the rest is native code in the host (Wasmtime runtime, libc).
