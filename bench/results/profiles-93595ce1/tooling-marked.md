## tooling-marked: 2 iterations, 2000 Hz, execution only

| % of samples | object | symbol |
| ---: | --- | --- |
| 85.43 | Wasm | `wasm[0]::function[182]` |
| 4.17 | Wasm | `fs_regex_write_units` |
| 3.98 | Wasm | `wasm[0]::function[179]` |
| 0.79 | Wasm | `wasm[0]::function[277]` |
| 0.50 | Wasm | `fs_call_scalar_explicit` |
| 0.34 | Wasm | `wasm[0]::function[98]` |
| 0.33 | Wasm | `fs_get_property_value_walk` |
| 0.21 | Wasm | `fs_read_named_property` |
| 0.21 | ferroscript | `<copying::CopyingCollection as GarbageCollection>::collect_increment` |

Wasm code: 95.8% of samples; the rest is native code in the host (Wasmtime runtime, libc).
