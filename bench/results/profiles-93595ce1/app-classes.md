## app-classes: 30 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 18.91 | Wasm | `variablemap_get` |
| 9.21 | Wasm | `fs_call_scalar_explicit` |
| 6.77 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 3.97 | Wasm | `get_variable_slow` |
| 3.27 | Wasm | `fs_read_named_property` |
| 3.05 | Wasm | `fs_get_property_value_walk` |
| 2.81 | Wasm | `propertymap_get` |
| 2.29 | Wasm | `fs_global_own_property_index` |
| 1.98 | Wasm | `fs_scope_read` |
| 1.75 | Wasm | `get_variable` |
| 1.68 | Wasm | `fs_declare_binding_shared` |
| 1.53 | Wasm | `fs_scope_read_binding` |
| 1.48 | Wasm | `fs_scalar_fallback` |
| 1.44 | Wasm | `fs_string_write` |
| 1.35 | Wasm | `get_value_of_property` |
| 1.29 | Wasm | `ToNumber` |
| 1.25 | Wasm | `fs_global_binding_property` |
| 1.22 | Wasm | `strict_equal` |
| 1.15 | Wasm | `fs_get_private_field` |
| 1.11 | Wasm | `mod_op` |
| 1.03 | Wasm | `get_property_or_array_value` |
| 0.87 | Wasm | `get_own_prototype` |
| 0.87 | Wasm | `get_propertymap` |
| 0.74 | Wasm | `fs_get_property_value_ordinary` |
| 0.74 | Wasm | `fs_get_numeric_index` |
| 0.74 | Wasm | `cast_ref_to_i32_bool` |
| 0.72 | Wasm | `fs_box_number` |
| 0.70 | Wasm | `fs_proxy_record` |
| 0.70 | Wasm | `fs_global_own_property` |
| 0.66 | Wasm | `fs_element_split_index` |
| 0.65 | Wasm | `assign_variable` |
| 0.61 | Wasm | `fs_call_scalar1` |
| 0.59 | Wasm | `fs_read_named_property_slow` |
| 0.59 | Wasm | `fs_binding_present` |
| 0.57 | Wasm | `get_property_sym` |
| 0.55 | Wasm | `fs_scalar_body_function-7` |
| 0.52 | Wasm | `fs_call_scalar3` |
| 0.50 | Wasm | `get_own_property` |
| 0.46 | Wasm | `fs_get_call_property` |
| 0.42 | Wasm | `fs_private_environment_at` |

Wasm code: 82.0% of samples; the rest is native code in the host (Wasmtime runtime, libc).
