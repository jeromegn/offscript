# Copying between Wasm GC arrays and linear memory

A fixed buffer can use linear memory starting at 256 KiB. A host result such
as a Node `randomBytes` buffer can still use a packed GC array at any size.
Copying between them used to check the storage representation for each byte.
This made a one-byte increase in the destination size unexpectedly expensive.

The typed-array and raw ArrayBuffer copy paths now select a direction once per
span and call the existing packed byte transfers. Blob and Fetch use the same
path. The two storage kinds cannot alias. Copies within one kind still use the
existing overlap-aware operations. The mixed transfer needs no staging buffer,
retained references or new host imports.

Offscript's Wasmtime fork can lower the two transfer loops to checked bulk
copies. The generated module also keeps their portable Wasm bodies when the
program omits public text codecs. To exercise the fallback, set
`OFFSCRIPT_CODEC_BULK=0` and use a fresh `OFFSCRIPT_CACHE_DIR` for each mode.

## Reproducing the measurement

Run from the repository root with an Offscript build on your path.

```sh
offscript run bench/web/typedarray/mixed-copy.mjs --node-compat
OFFSCRIPT_CODEC_BULK=0 OFFSCRIPT_CACHE_DIR="$(mktemp -d)" \
  offscript run tests/js/typedarray-mixed-byte-copy.js --link whole
```

The benchmark preallocates the views, warms each case, times repeated
`set` calls and checks the result outside the timed region. The following
medians compare ten alternating single-process runs against `60e2d3d81` on
one pinned CPU. These are warm copies on a shared host. Application latency
also depends on allocation, I/O and cache locality.

| Copy | Before | After |
| --- | ---: | ---: |
| Packed to linear, 64 B | 392 ns | 69 ns |
| Packed to linear, 4 KiB | 20.72 µs | 0.10 µs |
| Packed to a 262,143 B buffer | 3.59 µs | 3.50 µs |
| Packed to a 262,144 B buffer | 1,315 µs | 3.66 µs |
| Packed to linear, 4 MiB | 21.14 ms | 0.066 ms |
| Linear to packed, 4 MiB | 21.88 ms | 0.066 ms |
| Linear to linear, 4 MiB | 0.066 ms | 0.064 ms |

With four concurrent processes pinned to separate CPUs, the median 4 MiB
packed-to-linear copy took 21.52 ms before and 0.077 ms after across three
rounds. Compiling the regression with `--link whole` added 341 bytes to its
1,097,236-byte Wasm module.
