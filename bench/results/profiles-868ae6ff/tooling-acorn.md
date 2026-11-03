## tooling-acorn: 4 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 11.32 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 7.75 | Wasm | `fs_read_named_property_at` |
| 6.43 | Wasm | `fs_call_scalar_explicit` |
| 5.62 | Wasm | `fs_call_scalar_flip` |
| 4.01 | Wasm | `fs_read_method_at` |
| 3.75 | Wasm | `wasm[0]::function[182]` |
| 3.60 | Wasm | `set_property_value_at` |
| 3.11 | Wasm | `fs_scalar_body_Math_imul` |
| 2.88 | Wasm | `fs_call_scalar1` |
| 2.82 | Wasm | `fs_scalar_fallback` |
| 2.27 | Wasm | `cast_ref_to_i32_bool` |
| 2.22 | Wasm | `IsLessThan` |
| 2.20 | Wasm | `strict_equal` |
| 2.20 | Wasm | `fs_call_scalar` |
| 1.99 | Wasm | `fs_scalar_body_String_charCodeAt` |
| 1.65 | Wasm | `wasm[0]::function[179]` |
| 1.49 | Wasm | `fs_read_named_property_miss` |
| 1.47 | Wasm | `fs_read_primitive_holder_at` |
| 1.33 | Wasm | `wasm[0]::function[277]` |
| 1.33 | Wasm | `fs_call_scalar0` |
| 0.91 | Wasm | `ToNumber` |
| 0.89 | Wasm | `fs_call_scalar2` |
| 0.85 | Wasm | `fs_call_enter` |
| 0.85 | Wasm | `propertymap_get` |
| 0.84 | Wasm | `fs_require_call` |
| 0.80 | Wasm | `fs_new_instance` |
| 0.74 | Wasm | `fs_regex_load_subject` |
| 0.68 | Wasm | `fs_indexed_string_receiver` |
| 0.67 | Wasm | `fs_scalar_body_function-381` |
| 0.61 | Wasm | `fs_scalar_body_function-469` |

Wasm code: 74.8% of samples; the rest is native code in the host (Wasmtime runtime, libc).
