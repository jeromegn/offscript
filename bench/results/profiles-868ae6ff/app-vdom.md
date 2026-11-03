## app-vdom: 12 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 6.78 | Wasm | `fs_read_named_property_at` |
| 5.27 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 3.56 | Wasm | `fs_ordinary_property_names` |
| 3.33 | Wasm | `fs_read_named_property_miss` |
| 3.28 | Wasm | `strict_equal` |
| 3.22 | Wasm | `fs_string_write` |
| 3.22 | Wasm | `fs_call_scalar3` |
| 3.16 | Wasm | `fs_compact_store` |
| 2.91 | Wasm | `fs_call_scalar1` |
| 2.42 | Wasm | `cast_ref_to_i32_bool` |
| 2.10 | Wasm | `fs_get_property_value_walk` |
| 2.03 | Wasm | `fs_scalar_fallback` |
| 1.96 | Wasm | `fs_string_hash` |
| 1.84 | Wasm | `fs_scalar_body_walk-1` |
| 1.56 | Wasm | `fs_scalar_body_diffChildren-1` |
| 1.49 | Wasm | `fs_call_scalar2` |
| 1.47 | Wasm | `fs_get_numeric_index` |
| 1.42 | Wasm | `fs_scalar_body_expand-1` |
| 1.41 | Wasm | `fs_property_transition` |
| 1.29 | Wasm | `fs_call_scalar_flip` |
| 1.29 | Wasm | `fs_scalar_body_String_charCodeAt` |
| 1.18 | Wasm | `propertymap_get` |
| 1.15 | Wasm | `fs_order_ordinary_property_names` |
| 1.14 | Wasm | `fs_require_call` |
| 1.08 | Wasm | `fs_scalar_body_flatten-1` |
| 1.06 | Wasm | `fs_find_static_string` |
| 1.02 | Wasm | `fs_string_concat` |
| 1.00 | Wasm | `fs_string_code` |
| 0.95 | Wasm | `get_own_prototype` |
| 0.94 | Wasm | `fs_scalar_body_Array_isArray` |

Wasm code: 81.7% of samples; the rest is native code in the host (Wasmtime runtime, libc).
