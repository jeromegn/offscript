## tooling-terser: 3 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 16.93 | Wasm | `variablemap_get` |
| 8.70 | Wasm | `fs_call_scalar_explicit` |
| 7.87 | Wasm | `propertymap_get` |
| 5.54 | Wasm | `fs_get_property_value_walk` |
| 4.88 | Wasm | `get_own_prototype` |
| 3.86 | Wasm | `strict_equal` |
| 3.31 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 2.79 | Wasm | `get_value_of_property` |
| 2.46 | Wasm | `get_variable_slow` |
| 2.14 | Wasm | `fs_scope_read` |
| 2.10 | Wasm | `get_property_sym` |
| 1.69 | Wasm | `get_own_property` |
| 1.64 | Wasm | `fs_function_properties` |
| 1.50 | Wasm | `get_propertymap` |
| 1.50 | Wasm | `fs_proxy_record` |
| 1.40 | Wasm | `get_variable` |
| 1.38 | Wasm | `fs_get_property_value_ordinary` |
| 1.25 | Wasm | `fs_read_named_property_slow` |
| 1.20 | Wasm | `instance_of` |
| 1.09 | Wasm | `fs_ordinary_has_instance` |
| 1.00 | Wasm | `fs_scope_read_binding` |
| 1.00 | Wasm | `fs_get_call_property` |
| 0.87 | Wasm | `cast_ref_to_i32_bool` |
| 0.81 | Wasm | `fs_scalar_fallback` |
| 0.76 | Wasm | `is_true` |
| 0.68 | Wasm | `push-1` |
| 0.68 | Wasm | `fs_read_named_property` |
| 0.67 | Wasm | `is_object` |
| 0.60 | Wasm | `fs_string_code` |
| 0.59 | Wasm | `set_property_value` |
| 0.52 | Wasm | `propertymap_set` |
| 0.51 | Wasm | `fs_call_scalar1` |
| 0.49 | Wasm | `fs_binding_present` |
| 0.47 | Wasm | `fs_scalar_body_pop-1` |
| 0.42 | Wasm | `get_property_or_array_value` |
| 0.39 | Wasm | `writeF64AsAscii` |
| 0.31 | Wasm | `NumberToString` |
| 0.30 | Wasm | `fs_string_hash` |
| 0.29 | Wasm | `fs_collection_find` |
| 0.28 | Wasm | `wasm[0]::function[182]` |

Wasm code: 85.2% of samples; the rest is native code in the host (Wasmtime runtime, libc).
