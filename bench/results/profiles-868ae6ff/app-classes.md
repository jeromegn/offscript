## app-classes: 30 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 8.16 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 6.79 | Wasm | `fs_call_scalar_flip` |
| 4.95 | Wasm | `fs_read_named_property_at` |
| 4.87 | Wasm | `fs_read_named_property_miss` |
| 4.57 | Wasm | `fs_call_scalar_explicit` |
| 4.33 | Wasm | `fs_string_write` |
| 2.86 | Wasm | `fs_box_number` |
| 2.36 | Wasm | `fs_read_inherited_at` |
| 2.11 | Wasm | `IsLessThan` |
| 1.88 | Wasm | `fs_scalar_fallback` |
| 1.83 | Wasm | `strict_equal` |
| 1.80 | Wasm | `get_property_or_array_value` |
| 1.80 | Wasm | `fs_get_private_field` |
| 1.79 | Wasm | `propertymap_get` |
| 1.77 | Wasm | `fs_read_method_at` |
| 1.63 | Wasm | `cast_ref_to_i32_bool` |
| 1.55 | Wasm | `fs_template_concat` |
| 1.47 | Wasm | `variablemap_get` |
| 1.47 | Wasm | `fs_get_property_value_walk` |
| 1.41 | Wasm | `fs_get_numeric_index` |
| 1.39 | Wasm | `fs_call_scalar1` |
| 1.22 | Wasm | `get_own_prototype` |
| 1.14 | Wasm | `fs_scalar_body_function-223` |
| 1.06 | Wasm | `set_property_value_at` |
| 1.06 | Wasm | `fs_call_scalar0` |
| 0.90 | Wasm | `get_value_of_property` |
| 0.90 | Wasm | `fs_call_scalar2` |
| 0.89 | Wasm | `fs_private_environment_at` |
| 0.84 | Wasm | `fs_function_properties` |
| 0.82 | Wasm | `get_propertymap` |

Wasm code: 77.3% of samples; the rest is native code in the host (Wasmtime runtime, libc).
