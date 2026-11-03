## tooling-esprima: 4 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 14.22 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 10.62 | Wasm | `fs_read_named_property_at` |
| 8.43 | Wasm | `fs_call_scalar_flip` |
| 4.66 | Wasm | `fs_read_method_at` |
| 4.00 | Wasm | `cast_ref_to_i32_bool` |
| 3.98 | Wasm | `strict_equal` |
| 3.61 | Wasm | `fs_call_scalar_explicit` |
| 3.31 | Wasm | `fs_call_scalar1` |
| 2.79 | Wasm | `fs_scalar_body_String_charCodeAt` |
| 2.21 | Wasm | `fs_compact_store` |
| 2.18 | Wasm | `fs_read_primitive_holder_at` |
| 2.16 | Wasm | `set_property_value_at` |
| 2.13 | Wasm | `fs_call_enter` |
| 1.96 | Wasm | `fs_scalar_body_Math_imul` |
| 1.75 | Wasm | `IsLessThan` |
| 1.67 | Wasm | `fs_unboxed_strict_equal_2` |
| 1.60 | Wasm | `fs_call_scalar0` |
| 1.51 | Wasm | `create_object_literal` |
| 1.37 | Wasm | `fs_scalar_fallback` |
| 1.20 | Wasm | `fs_require_call` |
| 0.99 | Wasm | `fs_property_transition` |
| 0.98 | [unknown] | `0000000000000000` |
| 0.70 | Wasm | `fs_define_literal_named` |
| 0.67 | Wasm | `get_property_or_array_value` |
| 0.65 | Wasm | `NumberToString` |
| 0.64 | Wasm | `fs_string_code` |
| 0.61 | Wasm | `fs_box_number` |
| 0.59 | Wasm | `fs_indexed_string_receiver` |
| 0.58 | Wasm | `fs_string_equals_memory` |
| 0.55 | Wasm | `fs_scalar_body_function-500` |

Wasm code: 75.6% of samples; the rest is native code in the host (Wasmtime runtime, libc).
