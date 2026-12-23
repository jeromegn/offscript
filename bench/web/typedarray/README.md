# Typed-array benchmarks

Fixed-work programs for typed-array element access in the generic backend.
Each declares its work count on a line ending in `// work`;
`measure.py` compiles every program and a copy with a zero work count and
reports the difference of their user-space instruction counts
(`perf stat -e instructions:u`), so Wasmtime compilation, start-up and setup
are excluded.

| Program | Work |
| --- | --- |
| `f64.js` | `a[i] = a[i] * 0.5 + b[i]` over two 4,096-element `Float64Array`s, bounded by `a.length` |
| `i32.js` | `a[i] = (a[i] + b[i] * 3) \| 0` over `Int32Array`s |
| `u8.js` | `a[i] = (a[i] + b[i]) & 255` over `Uint8Array`s |
| `stencil.js` | five-point stencil `x[at - 1] + x[at + 1] + x[at - w] + x[at + w]`; `w` is a parameter, so `at + w` is not statically a Number |
| `image.js` | RGBA brightness/contrast and grayscale pass over a `Uint8ClampedArray` |
| `gather.js` | `out[i] = src[idx[i]]`: keys read from an `Int32Array` |
| `navier.js` | `bench/native-typescript/navier-stokes.ts` with its type annotations removed, six frames |

```sh
bench/web/typedarray/measure.py --cli new=target/test262/offscript --cli old=/path/to/reference/offscript
```
