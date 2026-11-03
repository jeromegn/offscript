## app-objects: 10 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 11.86 | Wasm | `propertymap_get` |
| 6.67 | Wasm | `fs_string_write` |
| 5.98 | Wasm | `propertymap_delete` |
| 5.73 | Wasm | `fs_call_scalar_explicit` |
| 5.27 | Wasm | `propertymap_set` |
| 3.41 | Wasm | `fs_scalar_fallback` |
| 2.66 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 2.54 | Wasm | `IsLessThan` |
| 2.27 | Wasm | `fs_box_number` |
| 2.02 | Wasm | `fs_string_concat` |
| 1.84 | Wasm | `Function_call` |
| 1.80 | Wasm | `fs_get_property_value_walk` |
| 1.71 | Wasm | `fs_scalar_body_appendRange-1` |
| 1.64 | Wasm | `fs_read_named_property_miss` |
| 1.57 | Wasm | `cast_ref_to_i32_bool` |
| 1.57 | Wasm | `strict_equal` |
| 1.55 | Wasm | `fs_call_scalar` |
| 1.23 | Wasm | `get_property_or_array_value` |
| 1.17 | Wasm | `fs_compact_store` |
| 1.16 | Wasm | `fs_read_named_property_at` |
| 1.16 | Wasm | `fs_call_explicit` |
| 1.15 | Wasm | `fs_call_scalar3` |
| 1.08 | Wasm | `fs_scalar_body_function-214` |
| 1.07 | Wasm | `fs_call_scalar1` |
| 1.01 | Wasm | `add` |
| 0.93 | Wasm | `fs_find_static_string` |
| 0.91 | Wasm | `fs_scalar_function_call` |
| 0.91 | Wasm | `fs_scalar_body_String_charCodeAt` |
| 0.82 | Wasm | `is_string` |
| 0.75 | Wasm | `fs_scalar_body_Object_hasOwnProperty` |

Wasm code: 86.8% of samples; the rest is native code in the host (Wasmtime runtime, libc).
