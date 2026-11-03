## tooling-csso: 2 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 6.69 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 6.56 | Wasm | `fs_read_named_property_at` |
| 4.91 | Wasm | `fs_get_property_value_walk` |
| 4.05 | Wasm | `propertymap_get` |
| 3.43 | Wasm | `fs_call_scalar` |
| 3.31 | Wasm | `fs_call_scalar_explicit` |
| 3.04 | Wasm | `fs_read_method_at` |
| 3.00 | Wasm | `fs_scalar_body_String_charCodeAt` |
| 2.82 | Wasm | `fs_function_properties` |
| 2.68 | Wasm | `fs_call_scalar1` |
| 2.45 | Wasm | `strict_equal` |
| 2.28 | Wasm | `fs_call_scalar_flip` |
| 2.23 | Wasm | `cast_ref_to_i32_bool` |
| 2.14 | Wasm | `fs_scalar_body_Object_hasOwnProperty` |
| 1.93 | Wasm | `fs_scalar_function_call` |
| 1.90 | Wasm | `fs_call_scalar3` |
| 1.69 | Wasm | `set_property_value_at` |
| 1.28 | Wasm | `fs_require_call` |
| 1.26 | Wasm | `propertymap_set` |
| 1.23 | Wasm | `fs_string_write` |
| 1.14 | Wasm | `fs_collection_find` |
| 1.06 | Wasm | `fs_call_enter` |
| 1.03 | Wasm | `fs_read_own_entry_at` |
| 0.99 | Wasm | `fs_scalar_body_function-380` |
| 0.99 | Wasm | `fs_read_named_property_miss` |
| 0.94 | Wasm | `fs_call_scalar2` |
| 0.79 | Wasm | `fs_call_scalar0` |
| 0.75 | Wasm | `fs_read_primitive_holder_at` |
| 0.74 | Wasm | `fs_scalar_body_function-382` |
| 0.68 | Wasm | `fs_indexed_string_receiver` |

Wasm code: 76.6% of samples; the rest is native code in the host (Wasmtime runtime, libc).
