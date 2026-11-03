## app-text: 5 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 21.81 | Wasm | `wasm[0]::function[182]` |
| 6.34 | Wasm | `fs_call_scalar_explicit` |
| 5.41 | Wasm | `wasm[0]::function[179]` |
| 4.62 | Wasm | `fs_scalar_body_String_charCodeAt` |
| 3.82 | Wasm | `fs_scalar_fallback` |
| 3.28 | Wasm | `IsLessThan` |
| 2.65 | Wasm | `cast_ref_to_i32_bool` |
| 2.36 | Wasm | `Function_call` |
| 2.32 | Wasm | `wasm[0]::function[267]` |
| 1.75 | Wasm | `fs_get_numeric_index` |
| 1.59 | Wasm | `fs_get_property_value_walk` |
| 1.58 | Wasm | `fs_regex_match_array` |
| 1.58 | Wasm | `wasm[0]::function[277]` |
| 1.53 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 1.50 | Wasm | `propertymap_get` |
| 1.44 | Wasm | `fs_call_scalar1` |
| 1.39 | Wasm | `fs_string_write` |
| 1.33 | Wasm | `fs_require_call` |
| 1.33 | Wasm | `strict_equal` |
| 1.31 | Wasm | `fs_call_explicit` |
| 1.20 | Wasm | `fs_indexed_string_receiver` |
| 1.13 | Wasm | `fs_scalar_body_Math_imul` |
| 1.09 | Wasm | `wasm[0]::function[35]` |
| 1.08 | Wasm | `fs_call_scalar2` |
| 1.08 | Wasm | `fs_read_primitive_holder_at` |
| 0.92 | Wasm | `propertymap_set` |
| 0.92 | Wasm | `fs_regexp_builtin_exec` |
| 0.91 | Wasm | `fs_compact_store` |
| 0.83 | Wasm | `wasm[0]::function[234]` |
| 0.82 | Wasm | `fs_box_number` |

Wasm code: 89.0% of samples; the rest is native code in the host (Wasmtime runtime, libc).
