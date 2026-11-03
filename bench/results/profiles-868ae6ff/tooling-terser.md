## tooling-terser: 3 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 6.67 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 5.84 | Wasm | `propertymap_get` |
| 5.58 | Wasm | `fs_call_scalar_explicit` |
| 5.42 | Wasm | `get_own_prototype` |
| 4.83 | Wasm | `fs_call_scalar_flip` |
| 4.24 | Wasm | `fs_function_properties` |
| 3.66 | Wasm | `fs_get_property_value_walk` |
| 3.24 | Wasm | `get_value_of_property` |
| 3.21 | Wasm | `fs_read_method_at` |
| 2.81 | Wasm | `strict_equal` |
| 2.60 | Wasm | `fs_read_named_property_miss` |
| 2.60 | Wasm | `fs_ordinary_has_instance` |
| 2.57 | Wasm | `fs_read_named_property_at` |
| 2.37 | Wasm | `fs_call_scalar1` |
| 2.01 | Wasm | `fs_scalar_fallback` |
| 1.95 | Wasm | `get_property_sym` |
| 1.94 | Wasm | `instance_of` |
| 1.85 | Wasm | `get_propertymap` |
| 1.47 | Wasm | `fs_get_property_value_ordinary` |
| 1.45 | Wasm | `cast_ref_to_i32_bool` |
| 1.30 | Wasm | `is_true` |
| 1.29 | Wasm | `fs_read_inherited_at` |
| 1.21 | Wasm | `fs_read_primitive_holder_at` |
| 1.04 | Wasm | `is_object` |
| 0.89 | Wasm | `set_property_value_at` |
| 0.82 | Wasm | `wasm[0]::function[179]` |
| 0.68 | Wasm | `get_property_value_sym` |
| 0.65 | Wasm | `fs_call_scalar2` |
| 0.58 | Wasm | `fs_require_call` |
| 0.58 | Wasm | `fs_call_scalar0` |

Wasm code: 76.9% of samples; the rest is native code in the host (Wasmtime runtime, libc).
