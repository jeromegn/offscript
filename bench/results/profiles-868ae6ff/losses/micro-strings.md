## micro-strings: 40 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 9.45 | Wasm | `fs_string_write` |
| 7.43 | Wasm | `fs_call_scalar_explicit` |
| 5.06 | Wasm | `fs_scalar_fallback` |
| 4.79 | Wasm | `fs_scalar_body_appendRange-1` |
| 4.46 | Wasm | `fs_indexed_string_receiver` |
| 4.44 | Wasm | `fs_scalar_body_String_charAt` |
| 4.26 | Wasm | `fs_scalar_body_String_charCodeAt` |
| 3.05 | Wasm | `Function_call` |
| 2.89 | Wasm | `fs_call_scalar` |
| 2.70 | Wasm | `IsLessThan` |
| 2.68 | Wasm | `cast_ref_to_i32_bool` |
| 2.50 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 2.50 | Wasm | `fs_box_number` |
| 2.36 | Wasm | `fs_require_call` |
| 2.31 | Wasm | `add` |
| 2.08 | Wasm | `fs_call_explicit` |
| 1.94 | Wasm | `fs_call_scalar3` |
| 1.94 | Wasm | `fs_string_concat` |
| 1.94 | Wasm | `fs_read_named_property_miss` |
| 1.53 | Wasm | `fs_call_scalar1` |
| 1.40 | ferroscript | `<wasmtime::runtime::type_registry::RegisteredType>::try_root` |
| 1.39 | Wasm | `fs_text_scan` |
| 1.39 | Wasm | `fs_scalar_body_String_slice` |
| 1.38 | Wasm | `fs_read_method_at` |
| 1.32 | Wasm | `fs_scalar_body_once-1` |
| 1.12 | Wasm | `fs_scalar_body_append-1` |
| 1.11 | Wasm | `strict_equal` |
| 0.97 | Wasm | `String_slice` |
| 0.97 | Wasm | `toUpperCase-1` |
| 0.97 | Wasm | `writeF64AsAscii` |

Wasm code: 89.6% of samples; the rest is native code in the host (Wasmtime runtime, libc).
