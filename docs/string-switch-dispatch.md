# String switch dispatch

For a non-suspending switch with 4–128 clauses whose case expressions are all string literals, the optimized frontend classifies the discriminant once. A primitive string supplies its UTF-16 length and, when available, a canonical name offset. Static strings carry the offset directly. Decoded enumeration keys can carry it in the existing packed name and slot hint. Other strings need no new hash, name lookup or cache entry.

The length selects a group of cases. Within that group a matching nonzero offset suffices. Different compilation units can assign different offsets to equal text, so every other comparison still checks content. Empty strings need only the length check. Cases in a group retain source order, including duplicate labels. Dispatch retains the original case index for fallthrough and the default clause. Non-string values take the unmatched path without coercion. Switches containing an effectful case expression keep their sequential checks.

The focused regression in [string-key-switch-guards.js](../tests/js/string-key-switch-guards.js) covers compact names, reassignment, equal-length labels, wide text, duplicate labels and observable coercion in a subsequent loose comparison.

On the integrated renderer build, seven paired CPU-0 samples of the warmed 4,000-minus-1,000 render delta measured 900,480 → 887,537 user instructions per render. The comparison used the same generated module with the switch guards reverted for the control. Allocation traffic stayed at 72,480 bytes per render and the reassembled module grew by 540 bytes. The new local is an integer and retains no additional GC roots.
