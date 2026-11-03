## app-generators: 10 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 8.26 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |
| 7.47 | Wasm | `fs_get_property_value_walk` |
| 5.15 | Wasm | `variablemap_get` |
| 5.07 | Wasm | `Generator_resume` |
| 3.20 | Wasm | `new_function` |
| 2.88 | Wasm | `fs_compact_store` |
| 2.71 | Wasm | `fs_declare_binding` |
| 2.64 | Wasm | `get_variable_slow` |
| 2.02 | Wasm | `fs_declare_binding_shared` |
| 1.92 | Wasm | `fs_scope_read` |
| 1.90 | Wasm | `fs_call_explicit` |
| 1.70 | Wasm | `generator-callback-15-loop-yield_star_loop$yield_star_iterator-1-start-11` |
| 1.64 | Wasm | `generator-callback-4-loop-loop-1-start-2` |
| 1.42 | Wasm | `get_variable` |
| 1.42 | Wasm | `fs_get_property_value_ordinary` |
| 1.42 | Wasm | `fs_iterator_call_with_value` |
| 1.32 | Wasm | `fs_scalar_fallback` |
| 1.26 | Wasm | `fs_call_scalar_explicit` |
| 1.21 | Wasm | `fs_iterator_result` |
| 1.20 | Wasm | `call_function` |
| 1.10 | Wasm | `variablemap_set` |
| 1.04 | Wasm | `get_iterator_next` |
| 1.04 | Wasm | `fs_iterator_step` |
| 0.96 | Wasm | `is_iterator_done` |
| 0.93 | Wasm | `first_argument_or_null` |
| 0.93 | Wasm | `generator-callback-17-loop-yield_star_loop$yield_star_iterator-1-start-3` |
| 0.88 | Wasm | `fs_string_write` |
| 0.82 | Wasm | `new_scope` |
| 0.81 | Wasm | `is_object` |
| 0.76 | Wasm | `propertymap_get` |

Wasm code: 73.8% of samples; the rest is native code in the host (Wasmtime runtime, libc).
