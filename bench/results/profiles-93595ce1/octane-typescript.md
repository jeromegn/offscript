## octane-typescript: 1 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 22.04 | Wasm | `propertymap_get` |
| 13.36 | Wasm | `fs_get_property_value_walk` |
| 9.76 | Wasm | `fs_call_scalar_explicit` |
| 6.12 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 4.97 | Wasm | `get_value_of_property` |
| 4.96 | Wasm | `fs_read_named_property_slow` |
| 4.24 | Wasm | `fs_read_named_property` |
| 3.38 | Wasm | `get_own_property` |
| 2.93 | Wasm | `set_property_value` |
| 2.75 | Wasm | `fs_set_named_after_own_miss` |
| 1.43 | Wasm | `fs_invalidate_array_indexed_prototype` |
| 1.17 | Wasm | `get_own_prototype` |
| 1.13 | Wasm | `propertymap_set` |
| 1.11 | Wasm | `fs_get_call_property` |
| 0.97 | Wasm | `variablemap_get` |
| 0.95 | Wasm | `get_propertymap` |
| 0.81 | Wasm | `cast_ref_to_i32_bool` |
| 0.79 | Wasm | `fs_try_compact_assignment` |
| 0.72 | Wasm | `fs_proxy_record` |
| 0.67 | Wasm | `get_variable` |
| 0.65 | Wasm | `loose_equal` |
| 0.63 | Wasm | `fs_scalar_body_String_charCodeAt` |
| 0.57 | Wasm | `fs_call_scalar3` |
| 0.56 | Wasm | `get_variable_slow` |
| 0.53 | Wasm | `get_property_or_array_value` |
| 0.50 | Wasm | `fs_get_property_value_ordinary` |
| 0.44 | Wasm | `strict_equal` |
| 0.44 | Wasm | `fs_call_scalar` |
| 0.37 | Wasm | `fs_call_scalar0` |
| 0.35 | [unknown] | `0000000000000000` |
| 0.35 | Wasm | `fs_call_scalar1` |
| 0.34 | Wasm | `fs_scope_read` |
| 0.33 | Wasm | `fs_compact_store` |
| 0.31 | Wasm | `fs_string_exotic_named_property` |
| 0.30 | Wasm | `fs_box_number` |
| 0.27 | Wasm | `set_property` |
| 0.27 | Wasm | `IsLessThan` |

Wasm code: 85.0% of samples; the rest is native code in the host (Wasmtime runtime, libc).
