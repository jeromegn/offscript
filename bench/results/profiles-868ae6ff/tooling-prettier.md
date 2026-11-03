## tooling-prettier: 2 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 10.85 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 9.21 | Wasm | `fs_call_scalar_flip` |
| 6.66 | Wasm | `fs_get_property_value_walk` |
| 5.13 | Wasm | `propertymap_get` |
| 4.87 | Wasm | `fs_call_scalar_explicit` |
| 4.52 | Wasm | `strict_equal` |
| 3.13 | Wasm | `fs_read_named_property_at` |
| 2.73 | Wasm | `fs_call_scalar1` |
| 2.62 | Wasm | `fs_scalar_fallback` |
| 2.05 | Wasm | `fs_read_named_property_miss` |
| 1.84 | Wasm | `fs_call_scalar3` |
| 1.31 | Wasm | `IsLessThan` |
| 1.30 | Wasm | `cast_ref_to_i32_bool` |
| 1.21 | Wasm | `wasm[0]::function[179]` |
| 1.11 | Wasm | `fs_read_method_at` |
| 1.02 | Wasm | `fs_call_explicit` |
| 0.93 | Wasm | `fs_function_properties` |
| 0.93 | Wasm | `fs_box_number` |
| 0.89 | Wasm | `fs_string_write` |
| 0.89 | Wasm | `fs_scalar_body_Array_isArray` |
| 0.88 | Wasm | `fs_read_primitive_holder_at` |
| 0.83 | Wasm | `get_value_of_property` |
| 0.74 | Wasm | `set_property_value_at` |
| 0.69 | Wasm | `get_property_or_array_value` |
| 0.66 | Wasm | `fs_compact_store` |
| 0.65 | Wasm | `fs_scalar_function_call` |
| 0.65 | Wasm | `fs_collection_find` |
| 0.63 | Wasm | `wasm[0]::function[182]` |
| 0.61 | Wasm | `get_own_property` |
| 0.60 | Wasm | `get_property_value` |

Wasm code: 69.7% of samples; the rest is native code in the host (Wasmtime runtime, libc).
