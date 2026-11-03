## tooling-typescript-transpile: 2 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 9.05 | Wasm | `fs_call_scalar_explicit` |
| 6.93 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 5.77 | Wasm | `strict_equal` |
| 5.07 | Wasm | `cast_ref_to_i32_bool` |
| 4.57 | Wasm | `fs_read_named_property_at` |
| 4.38 | Wasm | `propertymap_get` |
| 3.86 | Wasm | `fs_call_scalar_flip` |
| 3.86 | Wasm | `fs_scalar_fallback` |
| 3.81 | Wasm | `fs_call_scalar1` |
| 3.47 | Wasm | `propertymap_set` |
| 2.23 | Wasm | `fs_call_scalar2` |
| 2.07 | Wasm | `IsLessThan` |
| 1.69 | Wasm | `fs_box_number` |
| 1.55 | Wasm | `fs_call_scalar3` |
| 1.07 | Wasm | `fs_read_named_property_miss` |
| 1.02 | Wasm | `get_property_or_array_value` |
| 0.96 | Wasm | `logical_not` |
| 0.94 | Wasm | `fs_read_method_at` |
| 0.90 | Wasm | `fs_scalar_body_scan-1` |
| 0.84 | Wasm | `fs_collection_find` |
| 0.83 | Wasm | `set_property_value_at` |
| 0.79 | Wasm | `get_arguments_element` |
| 0.77 | Wasm | `fs_read_primitive_holder_at` |
| 0.75 | Wasm | `fs_call_enter` |
| 0.74 | Wasm | `ToNumber` |
| 0.71 | Wasm | `fs_get_property_value_walk` |
| 0.68 | Wasm | `fs_property_transition` |
| 0.67 | Wasm | `set_property_value_miss` |
| 0.66 | libc.so.6 | `__memmove_avx512_unaligned_erms` |
| 0.60 | Wasm | `greater_than_or_equal` |

Wasm code: 71.6% of samples; the rest is native code in the host (Wasmtime runtime, libc).
