## app-functional: 12 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 20.90 | Wasm | `variablemap_get` |
| 11.41 | Wasm | `fs_call_scalar_explicit` |
| 6.90 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 3.63 | Wasm | `get_variable_slow` |
| 2.65 | Wasm | `fs_global_own_property_index` |
| 2.16 | Wasm | `get_property_or_array_value` |
| 1.82 | Wasm | `fs_get_property_value_walk` |
| 1.72 | Wasm | `propertymap_get` |
| 1.57 | Wasm | `fs_scope_read` |
| 1.37 | Wasm | `cast_ref_to_i32_bool` |
| 1.33 | Wasm | `fs_scalar_fallback` |
| 1.17 | Wasm | `fs_global_binding_property` |
| 1.10 | Wasm | `get_own_property` |
| 1.05 | Wasm | `fs_box_number` |
| 1.03 | Wasm | `get_value_of_property` |
| 0.96 | Wasm | `fs_proxy_record` |
| 0.94 | Wasm | `get_variable` |
| 0.93 | Wasm | `fs_call_scalar` |
| 0.92 | Wasm | `fs_read_named_property` |
| 0.92 | Wasm | `get_propertymap` |
| 0.82 | Wasm | `fs_string_hash` |
| 0.82 | Wasm | `fs_find_static_string` |
| 0.80 | Wasm | `fs_global_own_property` |
| 0.73 | Wasm | `ToNumber` |
| 0.73 | Wasm | `fs_scope_read_binding` |
| 0.69 | Wasm | `fs_scalar_body_function-24` |
| 0.67 | Wasm | `get_own_prototype` |
| 0.66 | Wasm | `fs_declare_binding_shared` |
| 0.66 | Wasm | `strict_equal` |
| 0.66 | Wasm | `fs_declare_binding` |
| 0.64 | Wasm | `fs_call_scalar3` |
| 0.62 | Wasm | `fs_string_equals_memory` |
| 0.61 | Wasm | `fs_scalar_body_function-7` |
| 0.57 | Wasm | `fs_get_property_value_ordinary` |
| 0.56 | Wasm | `IsLessThan` |
| 0.53 | Wasm | `operator_in` |
| 0.52 | Wasm | `fs_ordinary_property_names` |
| 0.48 | Wasm | `fs_call_scalar1` |
| 0.46 | Wasm | `fs_string_write` |
| 0.46 | Wasm | `fs_binding_present` |

Wasm code: 81.8% of samples; the rest is native code in the host (Wasmtime runtime, libc).
