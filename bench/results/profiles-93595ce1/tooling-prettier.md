## tooling-prettier: 2 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 24.51 | Wasm | `variablemap_get` |
| 9.58 | Wasm | `propertymap_get` |
| 9.15 | Wasm | `fs_call_scalar_explicit` |
| 5.69 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 4.77 | Wasm | `fs_get_property_value_walk` |
| 2.63 | Wasm | `get_variable_slow` |
| 2.10 | Wasm | `fs_scope_read` |
| 1.95 | Wasm | `strict_equal` |
| 1.55 | Wasm | `get_value_of_property` |
| 1.54 | Wasm | `get_own_property` |
| 1.32 | Wasm | `fs_read_named_property_slow` |
| 1.26 | Wasm | `get_variable` |
| 1.11 | Wasm | `fs_get_property_value_ordinary` |
| 1.00 | Wasm | `fs_declare_binding_shared` |
| 0.96 | Wasm | `fs_scalar_fallback` |
| 0.96 | Wasm | `fs_get_call_property` |
| 0.95 | Wasm | `fs_proxy_record` |
| 0.94 | Wasm | `fs_scope_read_binding` |
| 0.81 | Wasm | `cast_ref_to_i32_bool` |
| 0.78 | Wasm | `get_own_prototype` |
| 0.77 | Wasm | `fs_declare_binding` |
| 0.76 | Wasm | `fs_read_named_property` |
| 0.74 | Wasm | `fs_call_scalar1` |
| 0.68 | Wasm | `push-1` |
| 0.68 | Wasm | `get_propertymap` |
| 0.64 | Wasm | `fs_string_code` |
| 0.62 | Wasm | `fs_scalar_body_pop-1` |
| 0.51 | Wasm | `fs_call_explicit` |
| 0.51 | Wasm | `fs_binding_present` |
| 0.50 | Wasm | `fs_function_properties` |
| 0.47 | Wasm | `fs_find_unit_string` |
| 0.46 | Wasm | `fs_call_scalar3` |
| 0.45 | Wasm | `propertymap_set` |
| 0.43 | Wasm | `get_property_or_array_value` |
| 0.43 | Wasm | `variablemap_set` |
| 0.38 | Wasm | `fs_find_static_string` |
| 0.37 | Wasm | `fs_delete_property_raw` |
| 0.37 | Wasm | `offset_to_string` |
| 0.37 | Wasm | `set_property_value` |
| 0.34 | Wasm | `fs_collection_find` |

Wasm code: 83.2% of samples; the rest is native code in the host (Wasmtime runtime, libc).
