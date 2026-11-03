## app-mapset: 5 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 19.83 | Wasm | `propertymap_get` |
| 12.05 | Wasm | `fs_call_scalar_explicit` |
| 6.47 | Wasm | `fs_get_property_value_walk` |
| 4.74 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 3.93 | Wasm | `fs_collection_cursor_next` |
| 3.45 | Wasm | `fs_collection_find` |
| 3.01 | Wasm | `fs_scalar_fallback` |
| 1.98 | Wasm | `fs_call_scalar_flip` |
| 1.75 | Wasm | `fs_read_named_property_slow` |
| 1.71 | Wasm | `strict_equal` |
| 1.54 | Wasm | `get_property_or_array_value` |
| 1.45 | Wasm | `fs_pair_local_box` |
| 1.44 | Wasm | `fs_string_write` |
| 1.44 | Wasm | `fs_read_method_at` |
| 1.43 | Wasm | `fs_find_static_string` |
| 1.27 | Wasm | `fs_scalar_body_function-217` |
| 1.26 | Wasm | `fs_read_named_property_miss` |
| 1.25 | Wasm | `fs_box_number` |
| 1.22 | Wasm | `fs_collection_hash` |
| 1.12 | Wasm | `IsLessThan` |
| 0.96 | Wasm | `fs_find_unit_string` |
| 0.94 | Wasm | `fs_string_hash` |
| 0.80 | Wasm | `fs_ordinary_property_names` |
| 0.79 | Wasm | `set_property_value` |
| 0.74 | Wasm | `fs_call_scalar1` |
| 0.67 | Wasm | `fs_scalar_body_Math_floor` |
| 0.64 | Wasm | `fs_compact_store` |
| 0.64 | Wasm | `is_string` |
| 0.64 | Wasm | `cast_ref_to_i32_bool` |
| 0.64 | Wasm | `fs_scalar_body_Map_get` |

Wasm code: 86.5% of samples; the rest is native code in the host (Wasmtime runtime, libc).
