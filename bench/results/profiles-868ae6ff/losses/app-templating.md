## app-templating: 10 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 6.95 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 5.21 | Wasm | `fs_string_write` |
| 4.49 | Wasm | `wasm[0]::function[182]` |
| 3.47 | Wasm | `fs_call_scalar_explicit` |
| 2.86 | Wasm | `wasm[0]::function[179]` |
| 2.42 | Wasm | `fs_require_call` |
| 2.34 | Wasm | `fs_scalar_body_String_charCodeAt` |
| 2.24 | Wasm | `fs_scalar_fallback` |
| 2.21 | Wasm | `propertymap_get` |
| 2.20 | Wasm | `fs_call_scalar1` |
| 2.18 | Wasm | `fs_string_hash` |
| 1.90 | Wasm | `strict_equal` |
| 1.84 | Wasm | `fs_regexp_require_object` |
| 1.68 | Wasm | `fs_scalar_body_Math_imul` |
| 1.40 | Wasm | `fs_get_property_value_walk` |
| 1.38 | Wasm | `fs_bit_xor` |
| 1.25 | Wasm | `IsLessThan` |
| 1.25 | Wasm | `fs_regexp_flag` |
| 1.10 | Wasm | `fs_read_primitive_holder_at` |
| 1.10 | Wasm | `fs_call_scalar2` |
| 1.07 | Wasm | `fs_call_scalar_flip` |
| 1.04 | Wasm | `call_function` |
| 1.03 | Wasm | `fs_read_named_property_at` |
| 1.03 | Wasm | `fs_join_dense_strings` |
| 1.03 | Wasm | `get_value_of_property` |
| 1.02 | Wasm | `fs_string_equals` |
| 0.96 | Wasm | `Function_call` |
| 0.96 | Wasm | `fs_string_concat` |
| 0.96 | Wasm | `fs_scalar_body_RegExp_replace` |
| 0.95 | Wasm | `fs_indexed_string_receiver` |

Wasm code: 75.7% of samples; the rest is native code in the host (Wasmtime runtime, libc).
