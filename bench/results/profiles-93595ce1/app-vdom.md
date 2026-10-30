## app-vdom: 12 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 11.04 | Wasm | `fs_call_scalar_explicit` |
| 4.79 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 4.60 | Wasm | `variablemap_get` |
| 4.01 | Wasm | `fs_read_named_property` |
| 3.15 | Wasm | `fs_get_property_value_walk` |
| 2.63 | Wasm | `propertymap_get` |
| 2.23 | Wasm | `get_property_or_array_value` |
| 2.18 | Wasm | `get_variable` |
| 2.07 | Wasm | `get_variable_slow` |
| 2.07 | Wasm | `cast_ref_to_i32_bool` |
| 1.98 | Wasm | `fs_compact_store` |
| 1.91 | Wasm | `fs_pair_local_box` |
| 1.91 | Wasm | `get_own_property` |
| 1.76 | Wasm | `strict_equal` |
| 1.75 | Wasm | `fs_proxy_record` |
| 1.59 | Wasm | `fs_read_named_property_slow` |
| 1.59 | Wasm | `fs_ordinary_property_names` |
| 1.54 | Wasm | `fs_scope_read` |
| 1.54 | Wasm | `fs_declare_binding_shared` |
| 1.43 | Wasm | `fs_get_property_value_ordinary` |
| 1.39 | Wasm | `fs_string_hash` |
| 1.34 | Wasm | `get_own_prototype` |
| 1.18 | Wasm | `fs_call_scalar3` |
| 1.18 | Wasm | `fs_string_equals_memory` |
| 1.09 | Wasm | `fs_string_write` |
| 1.02 | Wasm | `get_value_of_property` |
| 1.02 | Wasm | `get_propertymap` |
| 1.00 | Wasm | `fs_get_numeric_index` |
| 0.84 | Wasm | `fs_find_static_string` |
| 0.82 | Wasm | `fs_try_compact_assignment` |
| 0.77 | Wasm | `fs_box_number` |
| 0.75 | Wasm | `splice-1` |
| 0.75 | Wasm | `fs_scope_read_binding` |
| 0.73 | Wasm | `set_property_or_array_value` |
| 0.68 | Wasm | `fs_call_scalar1` |
| 0.66 | Wasm | `fs_scalar_fallback` |
| 0.66 | Wasm | `fs_declare_binding` |
| 0.64 | Wasm | `push-1` |
| 0.64 | Wasm | `fs_call_scalar2` |
| 0.61 | Wasm | `offset_to_string` |

Wasm code: 83.2% of samples; the rest is native code in the host (Wasmtime runtime, libc).
