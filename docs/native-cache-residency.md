# Resident memory of native cache files

On Linux the private compiler cache writes serialized native images in
64 KiB chunks. The bytes come from the same slice, with no intermediate
copy. Publication still uses a single temporary file and an atomic rename
after all writes succeed. No cache format, access check or invalidation
rule changes. Existing cached files keep their previous layout.

The size of contiguous writes can change how much file data is resident
when a fresh process executes a memory-mapped image. The effect depends
on the kernel, filesystem and page cache. In a sweep with byte-identical
images, smaller writes reduced mapped resident pages up to a cutoff around
64 KiB. Smaller chunks had similar residency and higher write overhead.
This changes the measured file-backed working set. The amount of machine
code, address space and live JavaScript data stays the same.

## Paired runs

Each of five alternating pairs used a fresh cache, one cold run and a new
process for a warmed 4,000-render CatalogPage run. CPU 3 hosted the CLI.
The whole-program input was the same Wasm file, and the runtime-linked
input was the same module graph. Each run checked the output length.
Medians include startup. Cold times include compilation, cache publication
and execution.

| Measurement | Whole before | Whole after | Linked before | Linked after |
| --- | ---: | ---: | ---: | ---: |
| Warm peak RSS, MiB | 46 | 41 | 49 | 44 |
| Warm PSS at sampled peak RSS, KiB | 44,839 | 39,743 | 48,383 | 43,704 |
| Warm anonymous pages, KiB | 14,476 | 14,524 | 11,984 | 11,972 |
| Warm elapsed, ms | 152 | 152 | 188 | 189 |
| Cold elapsed, ms | 7,772 | 7,805 | 9,224 | 9,285 |
| Cold peak RSS, MiB | 286 | 285 | 313 | 314 |

The runtime mapping alone went from 14,828 to 9,504 KiB resident in
the linked run. The cold runs took 0.4–0.7% longer. There was no clear
change in steady-state execution speed. The difference in peak RSS
will vary with file residency and the code paths each process executes.
