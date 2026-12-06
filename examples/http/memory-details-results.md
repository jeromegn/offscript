# HTTP memory details: measured results

Two rounds of fresh-process production-binary profiles, five seconds of traffic after 0.5 seconds warmup, two workers, HTTP/1.1 keepalive. Initial heap: 2 MiB per Wasm worker. The compiler child exits before sampling. Gateway upstream delay: 5 ms. Values below are medians of two runs; all sizes are binary units. These runs enable diagnostic sampling and GC event timers, so their timings and RSS are not interchangeable with uninstrumented performance runs.

Validated 1,842,134 production-profile requests, 912,969 allocator-profile requests, and 4,608 allocation-site requests. All request tables drained. Engine responses matched. 63 profiles completed.

## Resident pages immediately after traffic drains

No forced collection has occurred. This is the page-table partition, not allocation capacity. Clean linear-memory pages backed by the compiled image are counted under guest linear memory only. RSS counts shared aliases; PSS is provided below.

| Workload / clients | Offscript RSS MiB | QuickJS RSS MiB | Guest GC | Guest linear | Wasmtime code/data | Native executable | Host anonymous | Other mappings |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Empty / 32 | 22.00 | 14.96 | 4.00 | 0.11 | 2.94 | 9.99 | 2.52 | 2.44 |
| Products / 32 | 21.92 | 15.47 | 4.00 | 0.11 | 2.92 | 9.96 | 2.49 | 2.44 |
| Stats / 32 | 22.11 | 14.92 | 4.00 | 0.11 | 3.04 | 9.98 | 2.56 | 2.41 |
| JSON / 32 | 22.04 | 16.48 | 4.00 | 0.11 | 3.05 | 10.04 | 2.41 | 2.43 |
| JSON / 128 | 26.03 | 20.61 | 4.00 | 0.11 | 3.05 | 10.13 | 6.30 | 2.44 |
| Gateway (5 ms) / 32 | 25.82 | 20.05 | 4.00 | 0.11 | 3.31 | 10.48 | 5.49 | 2.43 |
| Gateway (5 ms) / 128 | 43.23 | 33.49 | 12.00 | 0.11 | 3.34 | 9.98 | 15.37 | 2.44 |
| 1 MiB proxy / 32 | 39.42 | 34.84 | 4.00 | 0.11 | 3.05 | 10.29 | 19.53 | 2.44 |
| 1 MiB proxy / 128 | 99.37 | 88.91 | 8.00 | 0.11 | 3.05 | 10.44 | 75.33 | 2.44 |

Portable Wasm files remain about **595–640 KiB**. The Wasmtime code/data column measures resident native machine code and metadata generated from those files.

Host anonymous includes Rust/C allocations, allocator slack/caches, stacks and runtime metadata. It is not all Wasmtime overhead or all live allocations. Native executable includes private relocated data as well as file-backed pages.

## Capacity, occupancy and retained guest state

Occupied bytes include uncollected garbage. Final live bytes are measured by one forced collection **after** all load/drained/idle snapshots; they do not measure liveness at peak concurrency. Copying GC capacity includes both semi-spaces. Peak post-GC is the sum of each worker's maximum, not necessarily a simultaneous live set.

| Workload / clients | GC capacity MiB | Linear capacity MiB | Occupied at drain MiB | Final live KiB | Peak post-GC MiB | Guest RSS after idle MiB | Packet buffer capacity bytes |
|---|---:|---:|---:|---:|---:|---:|---:|
| Empty / 32 | 4.00 | 8.25 | 1.11 | 161.0 | 0.16 | 0.523 | 384 |
| Products / 32 | 4.00 | 8.25 | 0.53 | 179.9 | 0.19 | 0.539 | 768 |
| Stats / 32 | 4.00 | 8.25 | 0.76 | 180.2 | 0.18 | 0.539 | 768 |
| JSON / 32 | 4.00 | 8.25 | 1.65 | 168.5 | 0.28 | 0.531 | 12119 |
| JSON / 128 | 4.00 | 8.25 | 1.42 | 168.5 | 0.28 | 0.531 | 12119 |
| Gateway (5 ms) / 32 | 4.00 | 8.25 | 1.11 | 182.8 | 0.76 | 0.543 | 768 |
| Gateway (5 ms) / 128 | 12.00 | 8.25 | 3.68 | 187.8 | 2.40 | 0.547 | 768 |
| 1 MiB proxy / 32 | 4.00 | 8.25 | 1.16 | 172.3 | 0.54 | 0.531 | 7538 |
| 1 MiB proxy / 128 | 8.00 | 8.25 | 1.86 | 177.3 | 1.25 | 0.535 | 8893 |

## GC and guest allocation traffic

GC durations are elapsed time, including root tracing and scheduling interruptions, summed across both workers. Maximum pause is the median of each run's largest event since initialization. Growth time excludes prerequisite GC and later page faults. Churn is derived from occupancy plus reclaimed bytes, including object headers/alignment; rolled-back allocations are excluded.

| Workload / clients | Collections during 5 s | Total GC ms | Largest GC ms | Heap growths since start | Growth ms | Aligned churn KiB/request |
|---|---:|---:|---:|---:|---:|---:|
| Empty / 32 | 2691 | 143.3 | 0.656 | 0 | 0.000 | 6.7 |
| Products / 32 | 7751 | 429.9 | 0.264 | 0 | 0.000 | 94.2 |
| Stats / 32 | 4817 | 266.3 | 0.795 | 0 | 0.000 | 20.3 |
| JSON / 32 | 4969 | 294.6 | 0.207 | 0 | 0.000 | 528.0 |
| JSON / 128 | 4954 | 298.5 | 1.276 | 0 | 0.000 | 528.0 |
| Gateway (5 ms) / 32 | 2796 | 372.7 | 0.987 | 0 | 0.000 | 116.3 |
| Gateway (5 ms) / 128 | 1515 | 675.2 | 1.469 | 3 | 0.069 | 116.3 |
| 1 MiB proxy / 32 | 13838 | 1186.5 | 3.724 | 0 | 0.000 | 2223.9 |
| 1 MiB proxy / 128 | 5786 | 1495.3 | 5.683 | 2 | 0.057 | 2224.1 |

## Process peaks, idle footprint and sharing

| Workload / clients | Offscript sampled peak MiB | QuickJS peak MiB | Offscript idle MiB | QuickJS idle MiB | Offscript PSS MiB | QuickJS PSS MiB | Compiled backing outside RSS MiB |
|---|---:|---:|---:|---:|---:|---:|---:|
| Empty / 32 | 22.00 | 14.96 | 18.41 | 14.96 | 19.81 | 12.84 | 0.45 |
| Products / 32 | 21.98 | 15.54 | 18.35 | 15.48 | 19.73 | 13.34 | 0.59 |
| Stats / 32 | 22.11 | 14.95 | 18.54 | 14.92 | 19.94 | 12.79 | 0.47 |
| JSON / 32 | 22.05 | 16.77 | 18.46 | 16.48 | 19.82 | 14.30 | 0.41 |
| JSON / 128 | 26.07 | 20.89 | 22.45 | 20.61 | 23.82 | 18.44 | 0.41 |
| Gateway (5 ms) / 32 | 26.07 | 20.19 | 22.24 | 20.05 | 23.61 | 17.90 | 0.37 |
| Gateway (5 ms) / 128 | 43.27 | 33.53 | 31.67 | 33.49 | 41.02 | 31.32 | 0.34 |
| 1 MiB proxy / 32 | 42.88 | 36.53 | 35.84 | 34.84 | 37.20 | 32.67 | 0.41 |
| 1 MiB proxy / 128 | 103.71 | 92.71 | 91.79 | 88.91 | 97.14 | 86.74 | 0.42 |

## Rust allocations: separate instrumented runs

One fresh-process run per case using a binary with `http-memory-diagnostics`. Requested-byte counters exclude direct C allocations, mmap, allocator bookkeeping and freed caches. Peak is the runtime-process high-water mark since startup. These rows have different timing/allocation costs from the production-binary rows above. Requested bytes cannot be subtracted from RSS to obtain an exact fragmentation total.

| Workload / clients | Offscript Rust live MiB | Offscript Rust peak MiB | QuickJS Rust live MiB | QuickJS Rust peak MiB | Offscript host anonymous RSS MiB | QuickJS host anonymous RSS MiB |
|---|---:|---:|---:|---:|---:|---:|
| Empty / 32 | 0.56 | 1.49 | 0.18 | 1.12 | 2.59 | 3.25 |
| Products / 32 | 0.57 | 1.50 | 0.19 | 1.13 | 2.55 | 3.27 |
| Stats / 32 | 0.57 | 1.51 | 0.19 | 1.12 | 2.50 | 3.39 |
| JSON / 32 | 0.58 | 1.52 | 0.78 | 1.81 | 2.50 | 4.46 |
| JSON / 128 | 0.60 | 4.30 | 0.63 | 4.58 | 6.32 | 8.42 |
| Gateway (5 ms) / 32 | 2.89 | 4.51 | 2.49 | 4.02 | 5.79 | 7.91 |
| Gateway (5 ms) / 128 | 9.50 | 15.16 | 3.15 | 9.45 | 15.88 | 19.48 |
| 1 MiB proxy / 32 | 5.49 | 16.89 | 5.09 | 16.33 | 20.02 | 21.94 |
| 1 MiB proxy / 128 | 19.92 | 64.66 | 18.76 | 60.42 | 73.75 | 76.41 |

## QuickJS engine memory and compiled artifacts

QuickJS's engine memory includes bytecode and engine objects; Wasm GC live bytes alone are not an equivalent total. Core Wasm bytes and serialized machine-code image sizes are on-disk/logical sizes, not RSS. Compiler peak belongs to the exited compiler process.

| Workload / clients | QuickJS used at drain MiB | QuickJS malloc MiB | QuickJS post-GC KiB | Core Wasm KiB | Compiled image MiB | Compiler peak RSS MiB |
|---|---:|---:|---:|---:|---:|---:|
| Empty / 32 | 0.58 | 0.65 | 593.3 | 595.3 | 3.41 | 509.5 |
| Products / 32 | 0.62 | 0.70 | 636.4 | 621.4 | 3.54 | 528.6 |
| Stats / 32 | 0.62 | 0.70 | 636.7 | 621.3 | 3.54 | 528.7 |
| JSON / 32 | 1.38 | 0.97 | 600.2 | 607.5 | 3.49 | 521.9 |
| JSON / 128 | 1.09 | 0.85 | 600.3 | 607.4 | 3.49 | 522.4 |
| Gateway (5 ms) / 32 | 1.40 | 1.72 | 618.8 | 640.1 | 3.71 | 553.4 |
| Gateway (5 ms) / 128 | 2.72 | 3.45 | 618.7 | 640.0 | 3.71 | 553.5 |
| 1 MiB proxy / 32 | 0.93 | 1.10 | 602.2 | 607.3 | 3.49 | 521.9 |
| 1 MiB proxy / 128 | 1.53 | 1.89 | 602.2 | 607.4 | 3.50 | 521.0 |

## Allocation sites and retained object types

Separate 512-request profiles, counters enabled, 32 MiB initial heap per worker, idle GC disabled and forced collections at the boundaries. Their RSS/timings are deliberately excluded from the production comparison. The larger heap avoids movement during the older allocation-site sampler. A site name is constructor/type/instruction. The API-created guest arrays are separate from Wasm instruction counters, and are already part of total guest allocation traffic, not an extra amount to add to the production churn.

### Empty / 32

| Largest Wasm allocation sites | Bytes/request |
|---|---:|
| `$fs_scalar_fallback / $JSArgs / array.new / bytes` | 768.0 |
| `$fs_compact_store / $PropertyValuesArray / array.new / bytes` | 720.1 |
| `$fs_http_utf8_decode_impl / $I32Array / array.new_default / bytes` | 688.0 |
| `$create_propertymap / $PropertyMap / struct.new / bytes` | 576.0 |
| `$create_array / $Array / struct.new / bytes` | 512.0 |

Host-created guest input arrays: 0.0 bytes and 0.00 arrays/request.

| Largest retained types after GC | Objects | Bytes |
|---|---:|---:|
| `$Function` | 752 | 36,096 |
| `$I32Array` | 488 | 18,912 |
| `$Number / $StackF64` | 576 | 18,432 |
| `$Property` | 542 | 17,344 |
| `$BindingMetadata / $StaticString` | 524 | 16,768 |

### Products / 32

| Largest Wasm allocation sites | Bytes/request |
|---|---:|
| `$add_string_to_static_string / $I32Array / array.new / bytes` | 13,984.0 |
| `$add_static_string_to_string / $I32Array / array.new / bytes` | 12,432.0 |
| `$add_strings / $I32Array / array.new / bytes` | 7,792.0 |
| `$fs_scalar_fallback / $JSArgs / array.new / bytes` | 7,712.0 |
| `$fs_scalar_body_Array_join / $I32Array / array.new / bytes` | 7,616.0 |

Host-created guest input arrays: 0.0 bytes and 0.00 arrays/request.

| Largest retained types after GC | Objects | Bytes |
|---|---:|---:|
| `$Function` | 774 | 37,152 |
| `$I32Array` | 586 | 24,544 |
| `$Property` | 616 | 19,712 |
| `$Number / $StackF64` | 594 | 19,008 |
| `$BindingMetadata / $StaticString` | 552 | 17,664 |

### Stats / 32

| Largest Wasm allocation sites | Bytes/request |
|---|---:|
| `$fs_scalar_fallback / $JSArgs / array.new / bytes` | 1,696.0 |
| `$add_string_to_static_string / $I32Array / array.new / bytes` | 1,616.0 |
| `$add_static_string_to_string / $I32Array / array.new / bytes` | 1,520.0 |
| `$fs_box_number / $Number / struct.new / bytes` | 1,016.1 |
| `$create_empty_string / $I32Array / array.new_fixed / bytes` | 992.0 |

Host-created guest input arrays: 0.0 bytes and 0.00 arrays/request.

| Largest retained types after GC | Objects | Bytes |
|---|---:|---:|
| `$Function` | 774 | 37,152 |
| `$I32Array` | 588 | 24,800 |
| `$Property` | 616 | 19,712 |
| `$Number / $StackF64` | 594 | 19,008 |
| `$BindingMetadata / $StaticString` | 552 | 17,664 |

### JSON / 32

| Largest Wasm allocation sites | Bytes/request |
|---|---:|
| `$fs_box_number / $Number / struct.new / bytes` | 75,416.1 |
| `$fs_scalar_fallback / $JSArgs / array.new / bytes` | 53,888.0 |
| `$add_string_to_static_string / $I32Array / array.new / bytes` | 52,688.0 |
| `$add_static_string_to_string / $I32Array / array.new / bytes` | 26,656.0 |
| `$writeF64AsAscii / $I32Array / array.new / bytes` | 21,840.0 |

Host-created guest input arrays: 0.0 bytes and 0.00 arrays/request.

| Largest retained types after GC | Objects | Bytes |
|---|---:|---:|
| `$Function` | 752 | 36,096 |
| `$I32Array` | 554 | 22,496 |
| `$Number / $StackF64` | 580 | 18,560 |
| `$Property` | 542 | 17,344 |
| `$BindingMetadata / $StaticString` | 538 | 17,216 |

### JSON / 128

| Largest Wasm allocation sites | Bytes/request |
|---|---:|
| `$fs_box_number / $Number / struct.new / bytes` | 75,416.1 |
| `$fs_scalar_fallback / $JSArgs / array.new / bytes` | 53,888.0 |
| `$add_string_to_static_string / $I32Array / array.new / bytes` | 52,688.0 |
| `$add_static_string_to_string / $I32Array / array.new / bytes` | 26,656.0 |
| `$writeF64AsAscii / $I32Array / array.new / bytes` | 21,840.0 |

Host-created guest input arrays: 0.0 bytes and 0.00 arrays/request.

| Largest retained types after GC | Objects | Bytes |
|---|---:|---:|
| `$Function` | 752 | 36,096 |
| `$I32Array` | 554 | 22,496 |
| `$Number / $StackF64` | 580 | 18,560 |
| `$Property` | 542 | 17,344 |
| `$BindingMetadata / $StaticString` | 538 | 17,216 |

### Gateway (5 ms) / 32

| Largest Wasm allocation sites | Bytes/request |
|---|---:|
| `$fs_scalar_fallback / $JSArgs / array.new / bytes` | 12,768.0 |
| `$create_propertymap / $PropertyMap / struct.new / bytes` | 6,672.4 |
| `$add_string_to_static_string / $I32Array / array.new / bytes` | 6,224.0 |
| `$create_array / $Array / struct.new / bytes` | 5,216.0 |
| `$writeF64AsAscii / $I32Array / array.new / bytes` | 5,152.0 |

Host-created guest input arrays: 0.0 bytes and 0.00 arrays/request.

| Largest retained types after GC | Objects | Bytes |
|---|---:|---:|
| `$Function` | 756 | 36,288 |
| `$I32Array` | 673 | 27,744 |
| `$Number / $StackF64` | 592 | 18,944 |
| `$BindingMetadata / $StaticString` | 558 | 17,856 |
| `$Property` | 542 | 17,344 |

### Gateway (5 ms) / 128

| Largest Wasm allocation sites | Bytes/request |
|---|---:|
| `$fs_scalar_fallback / $JSArgs / array.new / bytes` | 12,768.0 |
| `$create_propertymap / $PropertyMap / struct.new / bytes` | 6,672.4 |
| `$add_string_to_static_string / $I32Array / array.new / bytes` | 6,224.0 |
| `$create_array / $Array / struct.new / bytes` | 5,216.0 |
| `$writeF64AsAscii / $I32Array / array.new / bytes` | 5,152.0 |

Host-created guest input arrays: 0.0 bytes and 0.00 arrays/request.

| Largest retained types after GC | Objects | Bytes |
|---|---:|---:|
| `$Function` | 756 | 36,288 |
| `$I32Array` | 673 | 27,744 |
| `$Number / $StackF64` | 592 | 18,944 |
| `$BindingMetadata / $StaticString` | 558 | 17,856 |
| `$Property` | 542 | 17,344 |

### 1 MiB proxy / 32

| Largest Wasm allocation sites | Bytes/request |
|---|---:|
| `$fs_scalar_fallback / $JSArgs / array.new / bytes` | 22,726.9 |
| `$variablemap_set / $EntriesArray / array.new / bytes` | 15,900.4 |
| `$writeF64AsAscii / $I32Array / array.new / bytes` | 15,764.7 |
| `$new_function / $Function / struct.new / bytes` | 10,505.3 |
| `$new_scope / $Scope / struct.new / bytes` | 9,382.8 |

Host-created guest input arrays: 2,097,870.6 bytes and 32.69 arrays/request.

| Largest retained types after GC | Objects | Bytes |
|---|---:|---:|
| `$Function` | 752 | 36,096 |
| `$I32Array` | 571 | 23,488 |
| `$Number / $StackF64` | 582 | 18,624 |
| `$Property` | 542 | 17,344 |
| `$BindingMetadata / $StaticString` | 538 | 17,216 |

### 1 MiB proxy / 128

| Largest Wasm allocation sites | Bytes/request |
|---|---:|
| `$fs_scalar_fallback / $JSArgs / array.new / bytes` | 22,624.1 |
| `$variablemap_set / $EntriesArray / array.new / bytes` | 15,823.6 |
| `$writeF64AsAscii / $I32Array / array.new / bytes` | 15,696.0 |
| `$new_function / $Function / struct.new / bytes` | 10,457.5 |
| `$new_scope / $Scope / struct.new / bytes` | 9,344.8 |

Host-created guest input arrays: 2,098,031.0 bytes and 34.80 arrays/request.

| Largest retained types after GC | Objects | Bytes |
|---|---:|---:|
| `$Function` | 752 | 36,096 |
| `$I32Array` | 572 | 23,520 |
| `$Number / $StackF64` | 582 | 18,624 |
| `$Property` | 542 | 17,344 |
| `$BindingMetadata / $StaticString` | 538 | 17,216 |

## Measurement limits and reproducibility

The largest smaps-versus-pagemap drift during traffic was 2.90 MiB; the slowest bracketed scan took 338.6 ms. The maximum range-validation attempts used was 1. Worker snapshots and OS page scans are successive, not atomic. Active/reserve residency is omitted if GC switches spaces during a scan. Total guest residency is accepted only when base/capacity are stable. Sampling touches diagnostic code and allocations, so absolute RSS may be higher than the prior uninstrumented benchmark.

Raw reports include every worker, mappings, PSS/private/shared/dirty/clean/swap/hugepage totals, page-table size, minor/major faults, thread count, virtual/inaccessible mappings, host table capacities, packet buffers, copy counters, GC counters, engine allocation statistics, file backing, startup/compiler metrics, source/binary hashes and response digests. The Wasm process reserves about 16.6 GiB of virtual address space here; this is not RAM usage. These runs had no swap usage.

- [Production profiles](../../target/http-memory-details/production-matrix/summary.json)
- [Rust allocator profiles](../../target/http-memory-details/allocator-matrix/summary.json)
- [Combined numeric results](../../target/http-memory-details/results.json)
- Production server SHA-256: `ec337751fff23c30f7b8402a6bb707694c08f74eb48dcf70088f5046e4c49ee1`
- Allocator server SHA-256: `7c877d726f870de139de740b7dac8b4a6e3adb09a81913b8fc009ace45d44f81`

Validation: six HTTP heap/diagnostic integration tests; page-accounting/COW/growth-retry tests; all three maintained benchmark samplers (eight extra runs); unified CLI endpoint smoke test; full-response and per-load status/byte checks. No optimization policy was changed.
