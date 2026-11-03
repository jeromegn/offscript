## tooling-source-map: 4 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 16.07 | Wasm | `propertymap_get` |
| 7.74 | Wasm | `propertymap_set` |
| 4.78 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 3.32 | Wasm | `fs_call_scalar3` |
| 2.02 | Wasm | `fs_read_named_property_at` |
| 1.91 | Wasm | `wasm[0]::function[182]` |
| 1.87 | Wasm | `fs_call_scalar1` |
| 1.66 | Wasm | `cast_ref_to_i32_bool` |
| 1.63 | Wasm | `get_property_or_array_value` |
| 1.57 | Wasm | `fs_scalar_body_compareByOriginalPositions-1` |
| 1.52 | Wasm | `wasm[0]::function[179]` |
| 1.51 | Wasm | `fs_require_call` |
| 1.37 | Wasm | `IsLessThan` |
| 1.23 | Wasm | `fs_call_scalar_explicit` |
| 1.23 | Wasm | `fs_scalar_body_compareByGeneratedPositionsDeflated-1` |
| 1.22 | Wasm | `fs_read_method_at` |
| 1.20 | Wasm | `fs_get_property_value_walk` |
| 1.11 | Wasm | `fs_scalar_fallback` |
| 1.11 | Wasm | `call_function` |
| 1.11 | Wasm | `fs_call_scalar2` |
| 1.04 | Wasm | `fs_string_write` |
| 1.04 | Wasm | `fs_box_number` |
| 0.90 | Wasm | `fs_regexp_require_object` |
| 0.85 | Wasm | `get_value_of_property` |
| 0.84 | Wasm | `fs_pair_local_box` |
| 0.78 | Wasm | `fs_scalar_body_Math_floor` |
| 0.77 | Wasm | `fs_call_enter` |
| 0.76 | Wasm | `fs_read_named_property_miss` |
| 0.71 | Wasm | `fs_regexp_flag` |
| 0.70 | Wasm | `fs_read_primitive_holder_at` |

Wasm code: 73.9% of samples; the rest is native code in the host (Wasmtime runtime, libc).
