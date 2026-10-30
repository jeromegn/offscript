## tooling-acorn: 4 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 15.52 | Wasm | `propertymap_get` |
| 10.68 | Wasm | `fs_call_scalar_explicit` |
| 10.29 | Wasm | `fs_get_property_value_walk` |
| 7.99 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 3.59 | Wasm | `get_own_property` |
| 3.54 | Wasm | `get_value_of_property` |
| 3.31 | Wasm | `fs_read_named_property_slow` |
| 3.15 | Wasm | `fs_read_named_property` |
| 1.92 | Wasm | `set_property_value` |
| 1.87 | Wasm | `get_own_prototype` |
| 1.75 | Wasm | `variablemap_get` |
| 1.38 | Wasm | `strict_equal` |
| 1.35 | Wasm | `fs_compact_store` |
| 1.32 | Wasm | `fs_set_named_after_own_miss` |
| 1.27 | Wasm | `wasm[0]::function[182]` |
| 1.16 | Wasm | `get_variable_slow` |
| 1.10 | Wasm | `fs_scope_read` |
| 1.10 | Wasm | `fs_get_property_value_ordinary` |
| 1.06 | Wasm | `get_propertymap` |
| 1.05 | Wasm | `get_variable` |
| 0.99 | Wasm | `fs_get_call_property` |
| 0.96 | Wasm | `cast_ref_to_i32_bool` |
| 0.86 | Wasm | `fs_scalar_body_String_charCodeAt` |
| 0.83 | Wasm | `fs_try_compact_assignment` |
| 0.78 | Wasm | `fs_scalar_fallback` |
| 0.73 | Wasm | `fs_call_scalar` |
| 0.69 | Wasm | `fs_call_scalar1` |
| 0.66 | Wasm | `fs_proxy_record` |
| 0.62 | Wasm | `fs_string_exotic_named_property` |
| 0.62 | Wasm | `fs_scope_read_binding` |
| 0.61 | Wasm | `IsLessThan` |
| 0.56 | Wasm | `fs_property_transition` |
| 0.52 | Wasm | `ToNumber` |
| 0.51 | Wasm | `fs_invalidate_array_indexed_prototype` |
| 0.45 | Wasm | `wasm[0]::function[277]` |
| 0.43 | Wasm | `fs_primitive_string_length` |
| 0.40 | Wasm | `push-1` |
| 0.37 | Wasm | `fs_binding_present` |
| 0.35 | Wasm | `fs_function_properties` |
| 0.34 | Wasm | `Number_lessThan` |

Wasm code: 82.1% of samples; the rest is native code in the host (Wasmtime runtime, libc).
