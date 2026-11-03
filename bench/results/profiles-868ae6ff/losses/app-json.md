## app-json: 5 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 10.08 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 9.79 | Wasm | `fs_call_scalar_explicit` |
| 8.73 | Wasm | `strict_equal` |
| 7.38 | Wasm | `fs_string_write` |
| 3.50 | Wasm | `fs_scalar_fallback` |
| 3.41 | Wasm | `fs_get_property_value_walk` |
| 2.28 | Wasm | `fs_call_explicit` |
| 2.07 | Wasm | `fs_compact_store` |
| 2.01 | Wasm | `fs_template_concat` |
| 1.88 | Wasm | `Function_call` |
| 1.71 | Wasm | `type_of` |
| 1.64 | Wasm | `cast_ref_to_i32_bool` |
| 1.63 | Wasm | `fs_join_dense_strings` |
| 1.54 | Wasm | `encode-2` |
| 1.50 | Wasm | `fs_read_named_property_miss` |
| 1.39 | Wasm | `IsLessThan` |
| 1.35 | Wasm | `get_property_or_array_value` |
| 1.28 | Wasm | `fs_apply_property_descriptor` |
| 1.23 | Wasm | `fs_read_named_property_at` |
| 1.17 | Wasm | `fs_call_scalar3` |
| 1.13 | Wasm | `fs_has_named_property` |
| 1.00 | Wasm | `fs_call_scalar2` |
| 0.99 | Wasm | `propertymap_get` |
| 0.97 | Wasm | `fs_call_scalar_flip` |
| 0.94 | Wasm | `fs_property_transition` |
| 0.92 | Wasm | `create_object_literal` |
| 0.87 | Wasm | `fs_call_scalar1` |
| 0.85 | libc.so.6 | `__memmove_avx512_unaligned_erms` |
| 0.72 | Wasm | `internalize-1` |
| 0.68 | Wasm | `ToNumber` |

Wasm code: 76.9% of samples; the rest is native code in the host (Wasmtime runtime, libc).
