## octane-regexp: 4 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 38.25 | Wasm | `wasm[0]::function[182]` |
| 9.42 | Wasm | `fs_regex_builder_append` |
| 6.59 | Wasm | `wasm[0]::function[277]` |
| 4.46 | Wasm | `wasm[0]::function[179]` |
| 2.55 | Wasm | `fs_regex_write_units` |
| 2.19 | Wasm | `propertymap_get` |
| 1.96 | Wasm | `wasm[0]::function[267]` |
| 1.58 | Wasm | `fs_string_write` |
| 1.14 | Wasm | `fs_regexp_require_object` |
| 1.04 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 1.00 | Wasm | `fs_require_call` |
| 0.98 | Wasm | `fs_get_property_value_walk` |
| 0.98 | Wasm | `fs_regex_load_subject` |
| 0.87 | Wasm | `call_function` |
| 0.82 | Wasm | `fs_read_named_property_miss` |
| 0.81 | Wasm | `set_property_value` |
| 0.78 | Wasm | `fs_string_code` |
| 0.71 | Wasm | `fs_regexp_flag` |
| 0.67 | Wasm | `fs_regex_match_array` |
| 0.63 | Wasm | `wasm[0]::function[268]` |
| 0.62 | Wasm | `cast_ref_to_i32_bool` |
| 0.59 | Wasm | `fs_scalar_body_RegExp_exec` |
| 0.59 | Wasm | `wasm[0]::function[138]` |
| 0.55 | Wasm | `get_value_of_property` |
| 0.55 | Wasm | `wasm[0]::function[120]` |
| 0.55 | Wasm | `fs_get_numeric_index` |
| 0.52 | Wasm | `wasm[0]::function[35]` |
| 0.47 | Wasm | `wasm[0]::function[193]` |
| 0.43 | Wasm | `fs_scalar_body_RegExp_get_hasIndices` |
| 0.43 | Wasm | `fs_compact_store` |

Wasm code: 86.1% of samples; the rest is native code in the host (Wasmtime runtime, libc).
