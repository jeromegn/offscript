## tooling-babel-parser: 3 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 14.10 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 7.61 | Wasm | `fs_read_named_property_at` |
| 6.69 | Wasm | `fs_call_scalar_flip` |
| 3.85 | Wasm | `set_property_value_at` |
| 3.85 | Wasm | `fs_read_inherited_at` |
| 3.35 | Wasm | `fs_call_scalar1` |
| 3.28 | Wasm | `fs_read_named_property_miss` |
| 3.15 | Wasm | `cast_ref_to_i32_bool` |
| 3.08 | Wasm | `fs_read_method_at` |
| 3.05 | Wasm | `strict_equal` |
| 2.81 | Wasm | `fs_scalar_body_String_charCodeAt` |
| 2.53 | Wasm | `fs_call_scalar_explicit` |
| 2.12 | Wasm | `fs_scalar_body_Math_imul` |
| 2.02 | Wasm | `fs_read_primitive_holder_at` |
| 1.90 | Wasm | `fs_call_scalar` |
| 1.86 | Wasm | `fs_get_property_value_walk` |
| 1.39 | Wasm | `fs_call_scalar0` |
| 1.24 | Wasm | `fs_for_in_seen_insert` |
| 1.16 | Wasm | `fs_require_call` |
| 1.06 | Wasm | `fs_call_scalar2` |
| 0.92 | Wasm | `fs_scalar_fallback` |
| 0.79 | Wasm | `fs_call_enter` |
| 0.73 | Wasm | `fs_indexed_string_receiver` |
| 0.71 | Wasm | `ToNumber` |
| 0.71 | Wasm | `fs_compact_append` |
| 0.66 | [unknown] | `0000000000000000` |
| 0.58 | Wasm | `fs_for_in_seen_add` |
| 0.57 | Wasm | `fs_call_scalar3` |
| 0.57 | Wasm | `fs_property_transition` |
| 0.52 | Wasm | `fs_string_equals_memory` |

Wasm code: 70.2% of samples; the rest is native code in the host (Wasmtime runtime, libc).
