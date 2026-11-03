## octane-pdfjs: 6 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 10.65 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 7.93 | Wasm | `fs_string_write` |
| 7.92 | Wasm | `fs_call_scalar_flip` |
| 4.06 | Wasm | `fs_box_number` |
| 2.98 | Wasm | `ToNumber` |
| 2.97 | Wasm | `fs_get_numeric_index` |
| 2.36 | Wasm | `cast_ref_to_i32_bool` |
| 2.24 | Wasm | `fs_call_scalar1` |
| 2.17 | Wasm | `fs_scalar_fallback` |
| 1.67 | Wasm | `fs_string_concat` |
| 1.58 | Wasm | `get_property_or_array_value` |
| 1.48 | Wasm | `new_static_string` |
| 1.47 | Wasm | `fs_typedarray_set_f64_slow` |
| 1.33 | Wasm | `fs_scalar_body_String_charCodeAt` |
| 1.33 | Wasm | `fs_read_method_at` |
| 1.31 | Wasm | `fs_typedarray_get_f64_slow` |
| 1.26 | Wasm | `IsLessThan` |
| 1.21 | Wasm | `fs_set_numeric_index` |
| 1.16 | Wasm | `fs_read_primitive_holder_at` |
| 1.15 | Wasm | `strict_equal` |
| 1.12 | Wasm | `fs_read_named_property_at` |
| 1.09 | Wasm | `loose_equal` |
| 1.09 | libc.so.6 | `__memmove_avx512_unaligned_erms` |
| 1.02 | Wasm | `fs_global_own_property_index` |
| 0.99 | Wasm | `fs_number_to_int32` |
| 0.99 | Wasm | `set_property_value_at` |
| 0.91 | Wasm | `add` |
| 0.88 | Wasm | `fs_scalar_body_FlateStream_getCode-1` |
| 0.82 | Wasm | `fs_bit_shl` |
| 0.80 | Wasm | `fs_string_code` |

Wasm code: 73.1% of samples; the rest is native code in the host (Wasmtime runtime, libc).
