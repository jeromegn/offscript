## octane-pdfjs: 6 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 16.61 | Wasm | `variablemap_get` |
| 7.13 | Wasm | `fs_call_scalar_explicit` |
| 5.46 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 3.22 | Wasm | `get_variable_slow` |
| 2.83 | Wasm | `fs_get_property_value_walk` |
| 2.66 | Wasm | `cast_ref_to_i32_bool` |
| 2.46 | Wasm | `get_property_or_array_value` |
| 2.43 | Wasm | `fs_pair_local_box` |
| 2.26 | Wasm | `fs_string_write` |
| 2.22 | Wasm | `get_own_property` |
| 2.19 | Wasm | `fs_box_number` |
| 1.97 | Wasm | `propertymap_get` |
| 1.83 | Wasm | `set_property_or_array_value` |
| 1.58 | Wasm | `fs_scope_read` |
| 1.43 | Wasm | `get_variable` |
| 1.29 | Wasm | `ToNumber` |
| 1.24 | Wasm | `splice-1` |
| 1.15 | Wasm | `operator_in` |
| 1.15 | Wasm | `fs_pair_add_rr_split` |
| 1.11 | Wasm | `get_propertymap` |
| 1.08 | Wasm | `fs_get_numeric_index` |
| 1.04 | Wasm | `fs_read_named_property_slow` |
| 1.04 | Wasm | `is_null_or_undefined` |
| 0.93 | Wasm | `strict_equal` |
| 0.92 | Wasm | `fs_scope_read_binding` |
| 0.90 | Wasm | `fs_set_numeric_index` |
| 0.81 | Wasm | `IsLessThan` |
| 0.78 | Wasm | `get_own_prototype` |
| 0.75 | Wasm | `fs_string_concat` |
| 0.74 | Wasm | `fs_string_code` |
| 0.69 | Wasm | `get_value_of_property` |
| 0.67 | Wasm | `writeF64AsAscii` |
| 0.65 | Wasm | `fs_call_scalar1` |
| 0.65 | Wasm | `fs_scalar_fallback` |
| 0.64 | Wasm | `fs_proxy_record` |
| 0.56 | Wasm | `push-1` |
| 0.54 | Wasm | `assign_variable` |
| 0.53 | Wasm | `fs_unboxed_less_than_1` |
| 0.50 | Wasm | `new_static_string` |
| 0.50 | Wasm | `fs_find_unit_string` |

Wasm code: 84.8% of samples; the rest is native code in the host (Wasmtime runtime, libc).
