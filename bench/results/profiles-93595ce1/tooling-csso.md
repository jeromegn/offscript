## tooling-csso: 2 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 11.16 | Wasm | `propertymap_get` |
| 9.64 | Wasm | `fs_call_scalar_explicit` |
| 6.41 | Wasm | `fs_get_property_value_walk` |
| 6.02 | Wasm | `variablemap_get` |
| 5.19 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 3.31 | Wasm | `get_value_of_property` |
| 2.98 | Wasm | `get_own_property` |
| 2.69 | Wasm | `strict_equal` |
| 2.58 | Wasm | `get_variable_slow` |
| 2.36 | Wasm | `fs_scope_read` |
| 1.93 | Wasm | `get_variable` |
| 1.88 | Wasm | `fs_read_named_property_slow` |
| 1.85 | Wasm | `fs_read_named_property` |
| 1.81 | Wasm | `set_property_value` |
| 1.29 | Wasm | `fs_find_unit_string` |
| 1.23 | Wasm | `fs_get_call_property` |
| 1.14 | Wasm | `propertymap_set` |
| 1.13 | Wasm | `fs_string_hash` |
| 1.11 | Wasm | `fs_scope_read_binding` |
| 1.02 | Wasm | `fs_call_scalar` |
| 0.99 | Wasm | `get_propertymap` |
| 0.97 | Wasm | `fs_invalidate_array_indexed_prototype` |
| 0.93 | Wasm | `fs_scalar_fallback` |
| 0.92 | Wasm | `fs_string_equals_memory` |
| 0.90 | Wasm | `get_own_prototype` |
| 0.85 | Wasm | `fs_call_explicit` |
| 0.82 | Wasm | `cast_ref_to_i32_bool` |
| 0.81 | Wasm | `fs_proxy_record` |
| 0.77 | Wasm | `fs_binding_present` |
| 0.74 | Wasm | `fs_function_properties` |
| 0.67 | Wasm | `fs_scalar_body_String_charCodeAt` |
| 0.64 | Wasm | `fs_declare_binding_shared` |
| 0.61 | Wasm | `Function_call` |
| 0.56 | Wasm | `fs_call_scalar1` |
| 0.55 | Wasm | `fs_get_property_value_ordinary` |
| 0.51 | Wasm | `fs_memory_utf16_string` |
| 0.46 | Wasm | `fs_find_static_string` |
| 0.44 | Wasm | `fs_collection_find` |
| 0.44 | Wasm | `get_property_or_array_value` |
| 0.43 | Wasm | `fs_string_exotic_named_property` |

Wasm code: 81.9% of samples; the rest is native code in the host (Wasmtime runtime, libc).
