# Runtime arrays lane

Baseline: requested trunk merge 08d456f8. Own runtime-loop snapshots, ready runtime and warm units; CPUs 20–29 on a shared host. Release/main checks follow below when complete. No Test262 runner or suite is used.

## Current changes

| Commit | Change | Measured effect |
| --- | --- | --- |
| 205e1406 | Mixed Array Number-store and nonzero-offset fixed byte-view regressions | Baseline passes both scripts |
| This change | Validate a GC byte view's end once for numeric reads and writes | Three fewer instructions per small-byte access |

Construction validates offset + byte length against an i32-sized buffer. Their immutable sum cannot overflow; checking it against current storage length rejects the entire view after a shrink. Index bounds still reject negative, fractional, empty and out-of-range accesses. Tracking, detached and other storage representations retain the general fallback.

200k-operation micros (three counts each): Uint8Array/Int8Array reads save 0.242–0.258%; Uint8Array writes save 0.266%. Large linear, Int32, Float64 and ordinary Array controls stay within 0.003%.
Own before/after fixed matrix: 235.747466 -> 235.742802G (-0.00198%, effectively flat). Gameboy -0.1252%, PdfJS -0.0816%; Crypto +0.0014%, NavierStokes -0.0001%, Zlib -0.0027%. CodeLoad +0.192% includes host dynamic compilation; page +0.152% is being repeated separately.

Get/set helper native sizes: 1,871/4,240 -> 1,852/4,224 B. Core Wasm -14 B (1,573,502 -> 1,573,488); native text stays 8,577,024 B and cwasm stays 12,259,952 B. No new allocations, copies, fields, caches, roots, retained capacity or host crossings; no RSS win is established.
Receipts: target/runtime-loop-work/arrays-s9-{before,byte-extent}, target/arrays-s9-byte-{reads,stores,disassemble}.log.

## Correctness

12 focused whole-module variants pass (default/unoptimized). Encode-checked threshold-2 corpus: four variants, 26 interpreter entries, 10 compilations, zero failures. Independently linked threshold-inf corpus: four variants pass. Full library tests and release validation are running.
The new tests cover aliases, frozen/sealed cells, own/inherited setters, unusual Number keys, signed zero, NaN, conversion count, nonzero offsets, whole-view invalidation on shrink, regrowth, detachment and empty end views.

## Rejected store experiments

Writing an unboxed Number directly into boxed Array cells saves 5.4% in mixed-store micros, but adds three saved registers in fs_set_numeric_number. Inline materialization raises the matrix 0.1822%; factoring into a helper raises it 0.1856%. A tail call is also inlined: Crypto +0.52%, NavierStokes +0.89%, Gameboy +0.19%. All three variants were discarded; the setter is unchanged.
Early uncommitted forms failed Wasm validation (nonnullable local flow, then an attempted block result); the nullable form validated. No failed form was committed.
Native evidence: target/arrays-s9-{before,boxed-nullable,boxed-helper,boxed-tail}-fs_set_numeric_number.asm. A later codegen lane could investigate preserving cold allocation boundaries: the useful specialized path otherwise adds prologue/epilogue work to unrelated typed stores.

Next: finish release parity, main preparation/page/startup comparisons and Zoo scores. Indexed reads still dominate; typed-array brand checks still materialize and retest booleans in native code. The QuickJS RSS/fault gap remains.
