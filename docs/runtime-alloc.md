# Runtime allocation and strings lane

Session baseline c262e4b4, supplied main probe tracked separately. No Test262.
Current change: empty substring and JSON-slice results share the existing flat
empty primitive, as empty templates already did. Bootstrap construction and
placeholder allocations retain their existing paths.

## Cost and measurements

A returned empty primitive previously allocated a String wrapper (32 B in the
GC census). The shared value is already rooted: no new globals, cache entries,
capacity or backing arrays. It has neither rope data nor append ownership.
Boxed String objects remain independent; ASCII, Latin-1, wide and surrogate
append aliases are covered by the JS regression.

Ready runtimes, warm units, three process instruction counts, CPUs 20–29, shared
host. Own matching runtime-loop baseline/candidate:

| Workload | Before G | Scoped pooling G | Change |
| --- | ---: | ---: | ---: |
| 100k empty JSON parses | 0.238571 | 0.235575 | -1.256% |
| Earley-Boyer | 1.061486 | 1.0615 | flat |
| PDF.js | 3.489166 | 3.4892 | flat |
| Splay | 4.943296 | 4.9421 | -0.024% |
| Tiered page | 0.454928 | 0.4499 | -1.10%; scheduling-sensitive |
| Startup | 0.026877 | 0.0269 | flat |

Runtime native text / cwasm remain 8,593,408 / 12,273,616 B; raw Wasm remains
1,574,956 B. Do not infer resident-memory savings from the instruction result.
The held-1k-empty-JSON census measures 15,475 -> 14,475 allocations and
6,641/273,448 -> 5,641/241,448 live objects/B: exactly 1,000 wrappers / 32,000 B.
Both empty-string JS variants and the focused allocation-contract test pass.
The latter constructs its input through the runtime helper so both optional
String layouts are covered. Final release matrix and broader validation are
being completed in this session.

## Rejected experiment

Universal create_empty_string pooling removed only 320 of 5,129,891 Splay
allocations, including nine bootstrap wrappers / 288 live B. It changed GC
behavior enough to save 3.42% Splay instructions but cost 2.66% Earley-Boyer,
0.42% PDF.js and 6.3–7.1% tiered page instructions. A same-host comparison of
the two runtime images, with native helper sizes verified through perf maps,
reproduced those effects. No universal constructor pooling ships.

The first overlay attempts were invalid: relocated executables changed private
cache keys, and then copied files lacked the required 0600 permissions. Both
were detected by checking the loaded create_empty_string symbol size; only the
corrected s9-matched-v2 run established a same-host comparison.

## Remaining costs and audit

Empty placeholders in joins, property setters and JSON stringify still allocate.
Changing all of them together is not justified by the matrix above. Ordinary
objects still allocate a values backing in addition to their struct. These are
future targets, not measured resident-memory wins.

No unit format, object layout, host crossing, copied-byte count, property
ordering or string observable identity changes. The pool cannot retain any
application input or grow. Append can mutate an owner only; flattening can
mutate rope data only, so neither operation can alter the shared flat empty.

Receipts: target/runtime-loop-work/alloc-s9-{before,empty-results,
empty-micro-before,empty-micro-results}; s9-matched-v2; s9-json-census.
Earlier landed allocation work and complete historic matrices: runtime-perf.md.
