## tooling-typescript-transpile: 2 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 64.48 | Wasm | `variablemap_get` |
| 5.68 | Wasm | `fs_call_scalar_explicit` |
| 2.40 | Wasm | `propertymap_get` |
| 1.97 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 1.96 | Wasm | `strict_equal` |
| 1.45 | Wasm | `get_variable_slow` |
| 1.38 | Wasm | `propertymap_set` |
| 1.15 | Wasm | `fs_get_property_value_walk` |
| 1.11 | Wasm | `fs_scope_read` |
| 0.90 | Wasm | `get_variable` |
| 0.90 | Wasm | `cast_ref_to_i32_bool` |
| 0.70 | Wasm | `get_own_property` |
| 0.67 | Wasm | `fs_call_scalar1` |
| 0.56 | Wasm | `get_own_prototype` |
| 0.53 | Wasm | `fs_binding_present` |
| 0.52 | Wasm | `fs_scalar_fallback` |
| 0.44 | Wasm | `get_value_of_property` |
| 0.44 | Wasm | `fs_read_named_property` |
| 0.42 | Wasm | `fs_read_named_property_slow` |
| 0.41 | Wasm | `get_propertymap` |
| 0.39 | Wasm | `fs_scope_read_binding` |
| 0.35 | Wasm | `fs_box_number` |
| 0.28 | [unknown] | `0000000000000000` |
| 0.25 | Wasm | `fs_declare_binding_shared` |
| 0.22 | Wasm | `set_property_value` |
| 0.22 | Wasm | `wasm[0]::function[182]` |
| 0.22 | Wasm | `IsLessThan` |
| 0.21 | Wasm | `fs_set_named_after_own_miss` |

Wasm code: 88.0% of samples; the rest is native code in the host (Wasmtime runtime, libc).
