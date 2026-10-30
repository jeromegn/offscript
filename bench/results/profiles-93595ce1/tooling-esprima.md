## tooling-esprima: 4 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 17.50 | Wasm | `fs_call_scalar_explicit` |
| 8.91 | Wasm | `fs_get_property_value_walk` |
| 8.42 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 6.40 | Wasm | `fs_read_named_property` |
| 5.00 | Wasm | `propertymap_get` |
| 3.86 | Wasm | `get_own_property` |
| 2.39 | Wasm | `strict_equal` |
| 2.32 | Wasm | `fs_compact_store` |
| 2.26 | Wasm | `fs_read_named_property_slow` |
| 2.15 | Wasm | `get_value_of_property` |
| 1.93 | Wasm | `fs_get_call_property` |
| 1.79 | Wasm | `get_own_prototype` |
| 1.62 | Wasm | `cast_ref_to_i32_bool` |
| 1.35 | Wasm | `fs_scalar_body_String_charCodeAt` |
| 1.34 | Wasm | `get_propertymap` |
| 1.32 | Wasm | `create_object_literal` |
| 1.31 | Wasm | `set_property_value` |
| 1.27 | Wasm | `fs_try_compact_assignment` |
| 1.20 | Wasm | `fs_property_transition` |
| 1.14 | Wasm | `fs_get_property_value_ordinary` |
| 1.03 | Wasm | `fs_scalar_fallback` |
| 1.02 | Wasm | `fs_call_scalar1` |
| 0.84 | Wasm | `fs_string_exotic_named_property` |
| 0.84 | Wasm | `fs_proxy_record` |
| 0.78 | Wasm | `fs_string_code` |
| 0.72 | Wasm | `writeF64AsAscii` |
| 0.70 | Wasm | `get_variable` |
| 0.64 | Wasm | `IsLessThan` |
| 0.62 | Wasm | `variablemap_get` |
| 0.60 | Wasm | `ToNumber` |
| 0.58 | Wasm | `fs_scope_read` |
| 0.55 | Wasm | `push-1` |
| 0.53 | Wasm | `fs_call_scalar0` |
| 0.53 | Wasm | `NumberToString` |
| 0.51 | Wasm | `get_property_or_array_value` |
| 0.49 | Wasm | `fs_unboxed_strict_equal_2` |
| 0.46 | Wasm | `fs_string_equals_memory` |
| 0.42 | Wasm | `get_variable_slow` |
| 0.40 | Wasm | `fs_define_literal_named` |
| 0.39 | Wasm | `fs_scalar_body_Math_imul` |

Wasm code: 82.6% of samples; the rest is native code in the host (Wasmtime runtime, libc).
