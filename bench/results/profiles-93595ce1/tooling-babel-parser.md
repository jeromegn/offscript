## tooling-babel-parser: 3 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 35.32 | Wasm | `propertymap_get` |
| 10.52 | Wasm | `fs_get_property_value_walk` |
| 7.40 | Wasm | `fs_call_scalar_explicit` |
| 5.65 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 2.65 | Wasm | `get_value_of_property` |
| 2.55 | Wasm | `variablemap_get` |
| 2.27 | Wasm | `fs_read_named_property_slow` |
| 2.22 | Wasm | `get_own_property` |
| 1.85 | Wasm | `strict_equal` |
| 1.59 | Wasm | `fs_read_named_property` |
| 1.46 | Wasm | `set_property_value` |
| 1.39 | Wasm | `fs_set_named_after_own_miss` |
| 1.18 | Wasm | `fs_compact_store` |
| 1.12 | Wasm | `get_own_prototype` |
| 1.04 | Wasm | `fs_try_compact_assignment` |
| 1.00 | Wasm | `cast_ref_to_i32_bool` |
| 0.85 | Wasm | `fs_get_property_value_ordinary` |
| 0.77 | Wasm | `fs_scope_read` |
| 0.68 | Wasm | `fs_property_transition` |
| 0.64 | Wasm | `fs_get_call_property` |
| 0.63 | Wasm | `get_variable_slow` |
| 0.61 | Wasm | `fs_proxy_record` |
| 0.60 | Wasm | `get_variable` |
| 0.59 | Wasm | `fs_call_scalar1` |
| 0.54 | Wasm | `get_propertymap` |
| 0.50 | Wasm | `fs_call_scalar` |
| 0.49 | Wasm | `fs_scalar_body_String_charCodeAt` |
| 0.41 | Wasm | `fs_scalar_fallback` |
| 0.32 | Wasm | `fs_string_exotic_named_property` |
| 0.31 | Wasm | `fs_for_in_seen_insert` |
| 0.31 | Wasm | `offset_to_string` |
| 0.30 | Wasm | `push-1` |
| 0.28 | Wasm | `fs_binding_present` |
| 0.27 | Wasm | `fs_find_static_string` |
| 0.27 | Wasm | `ToNumber` |
| 0.27 | Wasm | `fs_invalidate_array_indexed_prototype` |
| 0.27 | Wasm | `fs_string_hash` |
| 0.25 | Wasm | `fs_string_equals_memory` |
| 0.23 | [unknown] | `0000000000000000` |
| 0.22 | Wasm | `fs_box_number` |

Wasm code: 84.2% of samples; the rest is native code in the host (Wasmtime runtime, libc).
