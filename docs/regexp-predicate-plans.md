# RegExp predicates on primitive strings

A whole program or linked unit can reuse a checked RegExp character class when a branch consumes the result of `receiver.test(text)`. The subject must already be a local. Effectful arguments keep their original evaluation order. A miss runs the ordinary method lookup and uses its original result conversion, including the distinction between a truthiness test and comparison with `false`.

## What a plan proves

The first eligible call checks the receiver and prototype shapes, the method key and both intrinsic slots, the class metadata, and a numeric `lastIndex`. The plan records the watched receiver id and the prototype watch epoch. Structural changes invalidate that epoch. Plain data writes can leave it untouched, so each probe also checks the current `exec`, `test`, `lastIndex` and matcher identity. Recompiling the RegExp replaces its matcher. A different matcher or receiver takes the general path even if the shape stays the same.

Only captureless static character classes with neither global nor sticky matching qualify. The plan keeps the two 64-bit ASCII masks. A narrow string whose matcher covers only code units 0–63 skips shifts for other units. Non-ASCII input that requires Unicode classification, ropes and wide dynamic strings take the existing scan or runtime path.

A direct call can reuse this probe if its first branch simply returns its string argument on a positive or negative test. The condition may also start with a strict length comparison joined by `||`. The optional comparison is pure for a primitive string. The probe must prove the branch on its own, read an already cached module binding, and stay within the original call depth limit. All other cases keep the call.

## Lifetime and memory

A whole program can use up to 32 plans across all dependencies. Each separately linked unit can use up to 16. Each eligible branch uses one plan until that budget is exhausted. Each can retain a static matcher, the initial realm's intrinsic prototype and the original `exec` function. The receiver is represented by a number. The plan does not retain subject strings, custom functions, last-index values or arbitrary pattern backing buffers.

A plan allocates a direct-mapped table only when it encounters a static subject. Its 64 entries hold the exact start and end offsets for 64 completed negative scans, consuming 512 bytes of payload. A collision causes another scan. Dynamic compilation can reuse addresses when an eval unit dies. Whole programs cache only immutable program data. Linked units also accept canonical names published in the runtime's ordered name table. On insertion a binary search verifies both the offset and length. An entry stays valid as the table grows or moves. Unpublished dynamic strings are still scanned, with no retained cache entry.

A linked unit's function table excludes runtime builtins. The compiler copies the runtime's `RegExp.prototype.test` code index into an immutable unit global shared by the slow path and the probe. Relocated name and feedback-cell addresses stay in the unit's own globals. If every use became a branch, the linker discards the unused value-returning helper.

## Verification

[The predicate regression](../tests/js/regexp-predicate-plan.js) exercises both branch senses, same-shape writes, non-string coercion, matcher replacement, prototype replacement, stateful flags, and narrow and wide text. [The linked regression](../tests/js/regexp-predicate-linked.js) mixes value and branch calls, evaluates same-sized strings in separate units, and replaces a prototype method from eval.

Five paired CPU-0 samples of the 4,000-minus-1,000 warmed Catalog renders measured 777,084 → 734,857 user instructions and 194,323 → 184,546 cycles per render. Both sides used the same compiler build with this pass disabled for the control. Allocation traffic held at 71,984 bytes per render. The 4,000-render module grew by 1,806 bytes. Reported resident GC memory rose from 5,615,616 to 5,709,824 bytes at the end of that run. The 4-product and 96-product HTML snapshots and 96 changing pages including escaped and non-ASCII text matched byte for byte.

For linked Catalog SSR, five paired CPU-0 samples of the 16,000-minus-2,000 render delta measured 1,374,758 → 1,315,768 user instructions and 376,942 → 355,112 cycles per render. GC allocation stayed at 75,299 bytes per render. At 1,000 renders the six linked units totaled 420,184 → 427,082 Wasm bytes and the resident GC heap grew by 8 KiB. The renderer, changing pages, and six split VM HTTP fixtures produced identical output. An earlier build with the same probes but two additional unused helpers saved 3.2% of VM user instructions per request. Throughput varied too much to establish a change.

The whole HTTP bundle contains 26 eligible branches. With a limit of
16, dependency order kept the last ten on the generic path. Raising the
limit to 32 allowed four additional calls to use a proven early return.
The 12-card application grew from 4,407,976 to 4,408,804 Wasm bytes.
Thirteen paired runs on CPU 7 replayed compact HTTP packets through the
guest with epoch interruption enabled. For the difference between 1,000
and 4,000 requests, median user instructions fell from 950,265 to 906,307
per request and cycles from 253,552 to 245,198. Allocation remained
88,024 bytes per request. The replay excludes sockets and host parsing.
