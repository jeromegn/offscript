# Tier-up compilation: cost, batching and caching

`run --tiered` interprets functions in tier 0 and compiles hot ones (1,000
entries and back edges) on background workers (docs/tier0-background-tierup.md).
This file measures what one tier-up compilation costs, then batches and caches
them. Measured on main c5799739 (release CLI) unless stated.

## Part 1: what a tier-up batch costs

`FERROSCRIPT_TIER_STATS=1` now prints one line per compiled batch
(`ferroscript-tier-up-compile`: functions, ids, Wasm, data and name bytes,
native code bytes, frontend and native thread-CPU milliseconds) and one per
installation (`ferroscript-tier-up-install`: link and entry-run thread-CPU
milliseconds on the guest thread). `FERROSCRIPT_TIMINGS=1` splits the
frontend into its passes. Deterministic tier-up
(`FERROSCRIPT_TIER_DETERMINISTIC=1`), default threshold:

| | app-vdom, 2 iterations | tooling-terser | octane-typescript |
| --- | ---: | ---: | ---: |
| batches / functions | 32 / 32 | 370 / 370 | 344 / 344 |
| functions compiled more than once | 0 | 0 | 0 |
| Wasm / native code bytes | 176 K / 397 K | 2.20 M / 5.06 M | 3.19 M / 5.84 M |
| frontend (worker CPU) | 164 ms | 2,035 ms | 1,945 ms |
| Cranelift (worker CPU) | 146 ms | 2,082 ms | 14,723 ms |
| link + install (guest CPU) | 13 ms | 153 ms | 138 ms |

Every request becomes its own module: the CLI's managed workers dispatch a
request as soon as a worker is free, and deterministic mode compiles each one
at the next safe point. Requests coalesce only while every worker is busy
(non-deterministic terser: 58 batches for 376 functions, 21 of them single).

Fitting cost against Wasm size over batches under 60 KB:

| per batch | fixed | per KB of Wasm |
| --- | ---: | ---: |
| frontend | 4.2–4.8 ms | 0.10–0.18 ms |
| Cranelift | ≈ 2 ms (the smallest batch is 2.2 KB of Wasm) | 0.63–0.95 ms |
| link (guest) | 0.39–0.41 ms | 0.013 ms per KB of data |

- **Frontend, fixed.** For a one-function batch the module-wide passes cost
  more than the function: per batch (terser, `FERROSCRIPT_TIMINGS`) lazy
  passes 2.1 ms (declaration printing 0.43, call protocol 0.38, lexical
  locals 0.32, encode 0.30, generator scan 0.29, numeric locals 0.28), table
  lowering 0.94 ms, emission 0.93 ms. Parsing and lowering the function is
  0.15 ms. The source is reparsed per batch; nothing is shared across batches.
- **Cranelift, fixed.** Each module carries again its unit-local helpers
  (`fs_unit_read_at`, `fs_local_call_enter/leave`, argument entries,
  `fs_dynamic_run/link`, `init`): about 2.2 KB of Wasm and 8–12 KB of
  native code for a one-function batch.
- **Linking, fixed.** Names, imports, a fresh 64 KiB guest page per module
  and instantiation: 0.4 ms of guest time per batch.
- **One outlier dominates typescript.** Its 47 KB `parseStatement` becomes
  one 284 KB Wasm function whose Cranelift compile takes 12–24 s of worker
  CPU (75% in regalloc2's backtracking allocator), while compiling the whole
  native program, this function included, takes 5.2 s on one thread. Not
  explained here; batching cannot help it, the cache does on later runs.

So for the typical one-function batch about 7 ms of the 10 ms it costs is
per-module overhead: frontend 4.5 ms, Cranelift about 2 ms, linking 0.4 ms.
