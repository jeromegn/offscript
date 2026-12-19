# RegExp predicates on primitive strings

A whole program can reuse a checked RegExp character class when a branch consumes the result of `receiver.test(text)`. The subject must already be a local. Effectful arguments keep their original evaluation order. A miss runs the ordinary method lookup and uses its original result conversion, including the distinction between a truthiness test and comparison with `false`.

## What a plan proves

The first eligible call checks the receiver and prototype shapes, the method key and both intrinsic slots, the class metadata, and a numeric `lastIndex`. The plan records the watched receiver id and the prototype watch epoch. Structural changes invalidate that epoch. Plain data writes can leave it untouched, so each probe also checks the current `exec`, `test`, `lastIndex` and matcher identity. Recompiling the RegExp replaces its matcher. A different matcher or receiver takes the general path even if the shape stays the same.

Only captureless static character classes with neither global nor sticky matching qualify. The plan keeps the two 64-bit ASCII masks. A narrow string whose matcher covers only code units 0–63 skips shifts for other units. Non-ASCII input that requires Unicode classification, ropes and wide dynamic strings take the existing scan or runtime path.

A direct call can reuse this probe if its first branch simply returns its string argument on a positive or negative test. The condition may also start with a strict length comparison joined by `||`. The optional comparison is pure for a primitive string. The probe must prove the branch on its own, read an already cached module binding, and stay within the original call depth limit. All other cases keep the call.

## Lifetime and memory

There are at most 16 plans per whole module, one per eligible branch. Each can retain a static matcher, the initial realm's intrinsic prototype and the original `exec` function. The receiver is represented by a number. The plan does not retain subject strings, custom functions, last-index values or arbitrary pattern backing buffers.

A plan allocates a direct-mapped table only when it encounters a static subject. Its 64 entries hold the exact start and end offsets for 64 completed negative scans, consuming 512 bytes of payload. A collision causes another scan. Only addresses in the immutable whole-program data can hit because dynamic compilation can recycle memory after releasing an eval unit.

## Verification

[The predicate regression](../tests/js/regexp-predicate-plan.js) exercises both branch senses, same-shape writes, non-string coercion, matcher replacement, prototype replacement, stateful flags, and narrow and wide text.

Five paired CPU-0 samples of the 4,000-minus-1,000 warmed Catalog renders measured 777,084 → 734,857 user instructions and 194,323 → 184,546 cycles per render. Both sides used the same compiler build with this pass disabled for the control. Allocation traffic held at 71,984 bytes per render. The 4,000-render module grew by 1,806 bytes. Reported resident GC memory rose from 5,615,616 to 5,709,824 bytes at the end of that run. The 4-product and 96-product HTML snapshots and 96 changing pages including escaped and non-ASCII text matched byte for byte.
