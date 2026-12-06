# Compression measurements

At least three paired repetitions on CPU 18; noisy cases receive additional repetitions. Throughput is the best warm run; instruction counts are medians of N minus zero controls. Each run processes 64 MiB total, as 64 serial 1-MiB streams or one 64-MiB stream. All non-chunk-overhead tests use 64-KiB input chunks. Both engines decode the same Node-produced compressed fixture. MiB/s always counts plaintext bytes, including for decompression and reverse piping. Instructions/input byte counts bytes actually supplied to the first transform, hence compressed bytes for decompression and reverse piping.

Offscript is the required wrapper test262 profile (Rust opt-level 2, debug assertions on); Node is 24.16.0. Offscript AOT compilation and common data preparation are excluded by the paired controls. Normal Node in-process JIT and GC activity remains part of its runtime. Text is a repeating ASCII paragraph; random is seeded xorshift with an 8-MiB period, longer than either encoder window. Brotli uses quality 5/window 20 in Offscript versus the Node default quality 11/window 22; these are API defaults, not equal-quality encoder comparisons. Deflate uses the library default level 6.

## Compression

| Format | Data | MiB | Offscript MiB/s | Node MiB/s | Offscript instructions/input B | Node instructions/input B |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| deflate | text | 1 | 738.8 | 343.4 | 33.0 | 50.2 |
| deflate | text | 64 | 788.4 | 367.7 | 32.6 | 50.3 |
| deflate | random | 1 | 52.5 | 55.7 | 288.3 | 155.3 |
| deflate | random | 64 | 51.9 | 55.9 | 289.3 | 156.6 |
| deflate-raw | text | 1 | 804.1 | 346.2 | 31.6 | 46.8 |
| deflate-raw | text | 64 | 799.1 | 380.0 | 31.2 | 47.4 |
| deflate-raw | random | 1 | 51.8 | 55.6 | 287.0 | 152.6 |
| deflate-raw | random | 64 | 50.7 | 56.0 | 287.9 | 153.0 |
| gzip | text | 1 | 790.8 | 368.8 | 31.7 | 50.6 |
| gzip | text | 64 | 825.7 | 378.0 | 31.3 | 50.9 |
| gzip | random | 1 | 54.5 | 58.6 | 287.0 | 155.5 |
| gzip | random | 64 | 53.6 | 58.9 | 288.0 | 156.6 |
| brotli | text | 1 | 772.4 | 87.0 | 29.2 | 163.0 |
| brotli | text | 64 | 850.4 | 60.6 | 29.6 | 257.1 |
| brotli | random | 1 | 353.3 | 5.0 | 43.5 | 3,362.6 |
| brotli | random | 64 | 293.2 | 1.8 | 52.6 | 3,575.8 |

## Decompression

| Format | Data | MiB | Offscript MiB/s | Node MiB/s | Offscript instructions/input B | Node instructions/input B |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| deflate | text | 1 | 2,694.9 | 568.1 | 1,882.5 | 2,645.3 |
| deflate | text | 64 | 1,719.9 | 599.5 | 1,925.5 | 2,378.4 |
| deflate | random | 1 | 3,633.3 | 439.6 | 3.2 | 10.8 |
| deflate | random | 64 | 3,075.1 | 432.6 | 3.2 | 9.2 |
| deflate-raw | text | 1 | 2,891.5 | 592.4 | 1,498.6 | 1,809.5 |
| deflate-raw | text | 64 | 1,779.9 | 715.7 | 1,526.7 | 1,416.5 |
| deflate-raw | random | 1 | 4,505.1 | 481.1 | 1.8 | 7.3 |
| deflate-raw | random | 64 | 4,084.8 | 493.8 | 1.9 | 5.8 |
| gzip | text | 1 | 3,077.2 | 581.6 | 1,511.8 | 2,675.4 |
| gzip | text | 64 | 1,935.7 | 653.8 | 1,548.2 | 2,495.4 |
| gzip | random | 1 | 4,558.4 | 446.1 | 1.9 | 11.3 |
| gzip | random | 64 | 4,094.4 | 487.4 | 2.0 | 9.5 |
| brotli | text | 1 | 4,879.9 | 482.1 | 15,511 | 266,676 |
| brotli | text | 64 | 1,179.2 | 562.2 | 4,271,927 | 6,173,512 |
| brotli | random | 1 | 4,475.2 | 470.7 | 1.8 | 7.1 |
| brotli | random | 64 | 4,295.6 | 527.5 | 1.5 | 5.5 |

## pipeThrough: compress → decompress

| Format | Data | MiB | Offscript MiB/s | Node MiB/s | Offscript instructions/input B | Node instructions/input B |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| deflate | text | 1 | 590.2 | 205.1 | 39.4 | 59.3 |
| deflate | text | 64 | 568.5 | 225.6 | 39.6 | 58.6 |
| deflate | random | 1 | 48.0 | 45.7 | 291.2 | 168.2 |
| deflate | random | 64 | 49.2 | 46.1 | 291.8 | 169.9 |
| deflate-raw | text | 1 | 598.9 | 220.2 | 36.7 | 52.6 |
| deflate-raw | text | 64 | 587.4 | 244.9 | 36.9 | 51.6 |
| deflate-raw | random | 1 | 51.4 | 48.7 | 288.5 | 161.5 |
| deflate-raw | random | 64 | 53.0 | 50.0 | 289.1 | 162.9 |
| gzip | text | 1 | 640.1 | 224.6 | 36.9 | 60.3 |
| gzip | text | 64 | 634.6 | 246.4 | 37.0 | 58.7 |
| gzip | random | 1 | 53.8 | 50.9 | 288.6 | 169.3 |
| gzip | random | 64 | 52.6 | 48.9 | 289.3 | 170.6 |
| brotli | text | 1 | 685.4 | 68.7 | 30.2 | 187.3 |
| brotli | text | 64 | 516.2 | 53.7 | 50.1 | 274.5 |
| brotli | random | 1 | 307.6 | 4.7 | 45.1 | 3,371.9 |
| brotli | random | 64 | 261.1 | 1.7 | 54.1 | 3,584.0 |

## pipeThrough: decompress → compress

| Format | Data | MiB | Offscript MiB/s | Node MiB/s | Offscript instructions/input B | Node instructions/input B |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| deflate | text | 1 | 586.3 | 190.4 | 11,198 | 17,164 |
| deflate | text | 64 | 532.7 | 206.7 | 11,458 | 17,427 |
| deflate | random | 1 | 51.5 | 47.3 | 291.1 | 167.7 |
| deflate | random | 64 | 49.7 | 45.5 | 292.2 | 170.2 |
| deflate-raw | text | 1 | 585.7 | 210.3 | 10,443 | 15,211 |
| deflate-raw | text | 64 | 538.3 | 222.0 | 10,661 | 15,405 |
| deflate-raw | random | 1 | 53.1 | 51.2 | 288.4 | 161.3 |
| deflate-raw | random | 64 | 53.0 | 50.5 | 289.5 | 163.6 |
| gzip | text | 1 | 639.3 | 207.2 | 10,438 | 17,284 |
| gzip | text | 64 | 579.0 | 232.5 | 10,703 | 17,623 |
| gzip | random | 1 | 53.8 | 50.9 | 288.6 | 168.3 |
| gzip | random | 64 | 52.4 | 48.8 | 289.6 | 170.8 |
| brotli | text | 1 | 663.4 | 59.4 | 425,531 | 2,746,273 |
| brotli | text | 64 | 491.6 | 50.7 | 14,584,418 | 97,137,667 |
| brotli | random | 1 | 327.3 | 4.9 | 45.1 | 3,371.1 |
| brotli | random | 64 | 283.6 | 2.2 | 53.8 | 3,585.1 |

## Compression output size

Output bytes per stream at the engine API defaults. Codec quality and block choices are implementation-defined.

| Format | Data | MiB | Offscript output B | Node output B |
| --- | --- | ---: | ---: | ---: |
| deflate | text | 1 | 3,675 | 3,675 |
| deflate | text | 64 | 227,913 | 227,958 |
| deflate | random | 1 | 1,048,752 | 1,048,902 |
| deflate | random | 64 | 67,119,440 | 67,129,345 |
| deflate-raw | text | 1 | 3,669 | 3,669 |
| deflate-raw | text | 64 | 227,907 | 227,952 |
| deflate-raw | random | 1 | 1,048,746 | 1,048,896 |
| deflate-raw | random | 64 | 67,119,434 | 67,129,339 |
| gzip | text | 1 | 3,687 | 3,687 |
| gzip | text | 64 | 227,925 | 227,970 |
| gzip | random | 1 | 1,048,764 | 1,048,914 |
| gzip | random | 64 | 67,119,452 | 67,129,357 |
| brotli | text | 1 | 81 | 74 |
| brotli | text | 64 | 525 | 191 |
| brotli | random | 1 | 1,048,581 | 1,048,581 |
| brotli | random | 64 | 67,109,084 | 67,109,072 |

## 1-KiB chunk overhead

1-MiB payloads, 64 streams per run. Incremental instructions per additional input chunk = (median instructions at 1 KiB − median instructions at 64 KiB) / additional chunk count. This includes source-view creation, promise/stream dispatch, host crossings, metadata/copies and codec chunking effects; it is not an isolated host-call latency. A dash means both chunk sizes submit exactly one compressed input chunk. Unresolved means the total-instruction sample ranges overlap; the parenthesized median difference is too noisy to isolate an overhead.

| Format | Data | Operation | Offscript instructions/additional chunk | Node instructions/additional chunk |
| --- | --- | --- | ---: | ---: |
| deflate | text | compress | 46,737 | 33,527 |
| deflate | text | decompress | 97,327 | unresolved (168,327) |
| deflate | random | compress | 47,104 | 37,070 |
| deflate | random | decompress | 74,037 | 48,849 |
| deflate-raw | text | compress | 46,619 | 33,464 |
| deflate-raw | text | decompress | 97,029 | 237,338 |
| deflate-raw | random | compress | 46,987 | 35,699 |
| deflate-raw | random | decompress | 73,896 | 49,437 |
| gzip | text | compress | 47,144 | 33,788 |
| gzip | text | decompress | 97,797 | unresolved (187,677) |
| gzip | random | compress | 47,534 | 37,790 |
| gzip | random | decompress | 74,423 | 48,642 |
| brotli | text | compress | 46,568 | 33,941 |
| brotli | text | decompress | — | — |
| brotli | random | compress | 46,555 | 36,388 |
| brotli | random | decompress | 73,902 | 49,688 |

## Resident memory

Whole-process peak RSS (VmRSS), median of three approximately 1-ms sampled peaks, in MiB. Each cell is Offscript / Node. Includes live data, retained allocator/GC capacity, input fixtures and process overhead; it must not be described as codec allocation alone. One and eight 1-MiB streams are kept active at a controlled pause; 64-MiB payloads use one stream. Output is drained and the final compressed byte withheld to keep decoders active during the pause, then supplied before closing. All streams are finished concurrently; reported peaks include close/trailer work, while raw steady fields cover only the pause. Startup compilation is warmed and excluded. File-backed pages are included; the raw records separately retain RssAnon. Sampling can miss short peaks. See the main document native allocation census for separate format-bounded host workspaces.

| Format | Data | Operation | 1 MiB, one stream | 1 MiB, eight streams | 64 MiB, one stream |
| --- | --- | --- | ---: | ---: | ---: |
| deflate | text | compress | 36.2 / 60.6 | 38.3 / 63.0 | 44.6 / 69.8 |
| deflate | text | decompress | 36.9 / 62.1 | 43.5 / 72.0 | 90.7 / 93.5 |
| deflate | random | compress | 37.1 / 61.9 | 42.4 / 69.4 | 47.9 / 78.3 |
| deflate | random | decompress | 38.1 / 63.1 | 41.7 / 69.2 | 119.6 / 151.4 |
| deflate-raw | text | compress | 35.9 / 60.5 | 38.3 / 63.0 | 44.5 / 69.4 |
| deflate-raw | text | decompress | 36.9 / 62.2 | 43.9 / 72.7 | 90.6 / 93.5 |
| deflate-raw | random | compress | 37.6 / 62.0 | 42.7 / 70.9 | 47.7 / 78.5 |
| deflate-raw | random | decompress | 38.1 / 63.0 | 42.1 / 69.3 | 119.8 / 151.3 |
| gzip | text | compress | 36.1 / 60.5 | 38.4 / 63.0 | 44.7 / 70.8 |
| gzip | text | decompress | 37.4 / 62.1 | 43.9 / 72.7 | 91.1 / 93.6 |
| gzip | random | compress | 37.1 / 61.9 | 42.5 / 70.6 | 47.9 / 78.3 |
| gzip | random | decompress | 38.2 / 63.0 | 41.7 / 69.4 | 119.3 / 151.3 |
| brotli | text | compress | 42.1 / 68.7 | 72.3 / 125.3 | 63.5 / 106.5 |
| brotli | text | decompress | 38.1 / 62.8 | 55.9 / 78.6 | 117.8 / 82.6 |
| brotli | random | compress | 43.1 / 85.7 | 88.9 / 200.1 | 78.0 / 147.5 |
| brotli | random | decompress | 38.9 / 63.7 | 49.4 / 77.6 | 117.4 / 145.9 |

## Sampling variation

Workloads run serially on a core outside the agent build/test CPU set. A first CPU-16 matrix encountered substantial build/test contention and was discarded; the complete matrix was rerun on CPU 18. Background host/UI activity remains, so elapsed throughput is approximate. Cases with more than 25% throughput range or 5% instruction range receive additional runs; raw samples remain available. Coefficients of variation below are computed per workload and then summarized across workloads.

| Dataset / engine | Median instruction CV | Maximum instruction CV | Median throughput CV | Maximum throughput CV |
| --- | ---: | ---: | ---: | ---: |
| 64-KiB / offscript | 0.00% | 0.01% | 1.29% | 19.22% |
| 64-KiB / node | 0.32% | 10.25% | 2.11% | 10.58% |
| 1-KiB / offscript | 0.00% | 0.00% | 1.11% | 19.00% |
| 1-KiB / node | 0.59% | 6.07% | 1.02% | 9.19% |

Variation records: [all workloads](variation.json).


Raw paired counters, elapsed times, load and sampled memory: [64-KiB workloads](performance.json), [1-KiB workloads](chunks-1k.json), [resident state](resident-memory.json).
