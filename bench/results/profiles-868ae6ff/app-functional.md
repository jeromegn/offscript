## app-functional: 12 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 10.03 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 5.47 | Wasm | `fs_get_property_value_walk` |
| 4.17 | Wasm | `fs_call_callback4` |
| 4.03 | Wasm | `fs_read_named_property_at` |
| 3.50 | Wasm | `fs_scalar_fallback` |
| 2.97 | Wasm | `fs_call_scalar1` |
| 2.42 | Wasm | `strict_equal` |
| 2.15 | Wasm | `propertymap_get` |
| 2.08 | Wasm | `get_property_or_array_value` |
| 1.76 | Wasm | `fs_scalar_body_String_charCodeAt` |
| 1.61 | Wasm | `fs_call_scalar_explicit` |
| 1.54 | Wasm | `IsLessThan` |
| 1.43 | Wasm | `fs_call_scalar2` |
| 1.42 | Wasm | `fs_string_write` |
| 1.32 | Wasm | `array_set_length` |
| 1.32 | Wasm | `fs_call_enter` |
| 1.32 | Wasm | `fs_read_named_property_miss` |
| 1.21 | Wasm | `fs_string_flat` |
| 1.21 | Wasm | `fs_array_iterator_length` |
| 1.21 | Wasm | `fs_array_merge_sort` |
| 1.20 | Wasm | `fs_compact_store` |
| 1.01 | Wasm | `fs_scalar_body_Math_imul` |
| 0.97 | Wasm | `fs_string_hash` |
| 0.95 | Wasm | `fs_box_number` |
| 0.88 | Wasm | `cast_ref_to_i32_bool` |
| 0.88 | Wasm | `fs_scalar_body_function-248` |
| 0.87 | Wasm | `fs_collection_find` |
| 0.84 | Wasm | `fs_spread_append` |
| 0.77 | Wasm | `fs_spread_into_array` |
| 0.77 | Wasm | `fs_array_iterator_step` |

Wasm code: 75.1% of samples; the rest is native code in the host (Wasmtime runtime, libc).
