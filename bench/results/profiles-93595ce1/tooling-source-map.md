## tooling-source-map: 4 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 11.93 | Wasm | `fs_call_scalar_explicit` |
| 11.35 | Wasm | `propertymap_set` |
| 4.78 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 4.23 | Wasm | `fs_get_property_value_walk` |
| 4.20 | Wasm | `propertymap_get` |
| 2.56 | Wasm | `fs_read_named_property` |
| 2.53 | Wasm | `variablemap_get` |
| 1.95 | Wasm | `wasm[0]::function[182]` |
| 1.79 | Wasm | `get_own_property` |
| 1.78 | Wasm | `fs_call_scalar3` |
| 1.58 | Wasm | `get_value_of_property` |
| 1.49 | Wasm | `get_property_or_array_value` |
| 1.44 | Wasm | `get_own_prototype` |
| 1.34 | Wasm | `get_variable_slow` |
| 1.23 | Wasm | `fs_scope_read` |
| 1.17 | Wasm | `fs_call_explicit` |
| 1.12 | Wasm | `set_property_or_array_value` |
| 1.05 | Wasm | `fs_get_call_property` |
| 1.04 | Wasm | `cast_ref_to_i32_bool` |
| 1.04 | Wasm | `fs_get_property_value_ordinary` |
| 1.01 | Wasm | `fs_proxy_record` |
| 0.89 | Wasm | `fs_declare_binding_shared` |
| 0.86 | Wasm | `get_variable` |
| 0.86 | Wasm | `fs_string_write` |
| 0.84 | Wasm | `fs_read_named_property_slow` |
| 0.80 | Wasm | `get_propertymap` |
| 0.72 | Wasm | `wasm[0]::function[179]` |
| 0.72 | Wasm | `fs_find_static_string` |
| 0.70 | Wasm | `fs_string_equals_memory` |
| 0.67 | Wasm | `IsLessThan` |
| 0.62 | Wasm | `fs_scope_read_binding` |
| 0.59 | Wasm | `fs_compact_store` |
| 0.57 | Wasm | `fs_memory_utf16_string` |
| 0.56 | Wasm | `fs_string_hash` |
| 0.51 | Wasm | `strict_equal` |
| 0.50 | Wasm | `fs_unboxed_strict_not_equal_2` |
| 0.49 | Wasm | `fs_scalar_fallback` |
| 0.48 | Wasm | `push-1` |
| 0.47 | Wasm | `ToNumber` |
| 0.47 | Wasm | `set_property_value` |

Wasm code: 80.2% of samples; the rest is native code in the host (Wasmtime runtime, libc).
