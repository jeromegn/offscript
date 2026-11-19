# Own-property queries

The [follow-up measurements](#first-use-promotion-and-dictionary-follow-up) revisit the short CLI runs, dictionary predicates and descriptor misses after the initial query optimization.

The engine-only reproduction uses a Browser Store and a classic script in a document realm. `ap`, the descriptor reader, the presence predicate and the expected method are captured before timing. The loop calls a zero-argument callback and writes its return to a global lexical sink. Each figure is page-thread retired user instructions per iteration. The comparison starts at round three (`23588bb8`). Threshold 2 promotes hot JS functions. An infinite threshold keeps them interpreted.

| Embedder callback | Promoted before → after | Interpreted before → after |
| --- | ---: | ---: |
| control | 561 → 561 | 1,492 → 1,489 |
| descriptor | 2,236 → 987 | 3,622 → 2,840 |
| check | 3,336 → 1,019 | 6,042 → 3,298 |
| Whole guard over control | 2,775 → 458 | 4,550 → 1,809 |

The embedder reported 2,084 / 5,638 / 9,441 total at 95b48a8d for its control, descriptor and complete guard. Its callback driver and engine revision differ from this comparison. All deltas below use a matched control from the same fixture, tier and binary.

## What a lookup executes

A static query evaluates the binding for `Object`, reads the current property, evaluates the object and key, then calls the function. A prototype method evaluates its receiver and performs a method lookup, which may walk the prototype chain. The long `.call` spelling adds the public constructor, its prototype and that prototype’s current method. A captured method still has to read its live `call` property. For `in`, the right operand must be an object and each prototype can supply the property. A proxy can intercept an own query or the membership test with different traps.

For a linked identifier-like literal, baseline membership goes to the named HasProperty helper with an integer offset and there is no builtin to reach. For a runtime string, the ordinary-chain helper resolves the text to a canonical name and checks each map. A compact map uses its key filter, the validated slot hint and the shape’s key array or index. A dictionary uses its key index, with exact local-text lookup when needed. Any unhandled prototype can require the general HasProperty operation. A miss on the first object therefore does different work for `in` and for an own predicate.

Before this change the static presence builtin extracted its arguments, applied receiver and key conversions and dispatched to a representation-specific own lookup. The prototype method already had a short path on ordinary objects. Enumerable queries and reflection often needed a Property record. Returning a descriptor constructed an ordinary object, selected data or accessor fields, and performed four ordinary named additions. Reading `d.value` then made another property lookup. A miss returned `undefined` before allocation.

The following baseline PMU boundaries are inclusive, rounded instructions per operation. A diagnostic runtime brackets individual calls in Wasm and measures the cost of an adjacent empty host crossing to correct the samples. Parent and child costs overlap. A dash means the marker was not reached. The uninstrumented totals below include callee resolution, call/return and the callback. Compiler inlining and bytecode dispatch prevent treating all of that residual as a single conversion or lookup. The ordinary-hit sample uses the compact receiver and literal key.

| Baseline, promoted / interpreted | Argument reads | ToObject | ToPropertyKey | Presence | Name resolution | Compact slot | Reflect lookup | Create descriptor | Four adds |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Object.hasOwn | 27 / 27 | – / – | 197 / 197 | 362 / 362 | 96 / 96 | 31 / 31 | – / – | – / – | – / – |
| o.hasOwnProperty | 14 / 14 | – / – | – / – | – / – | 69 / 85 | 30 / 30 | – / – | – / – | – / – |
| Object.prototype.hasOwnProperty.call | 14 / 14 | – / – | – / – | – / – | 69 / 85 | 30 / 30 | – / – | – / – | – / – |
| has.call | 14 / 14 | – / – | – / – | – / – | 69 / 85 | 30 / 30 | – / – | – / – | – / – |
| in | – / – | – / – | – / – | – / – | – / – | – / – | – / – | – / – | – / – |
| propertyIsEnumerable | 16 / 16 | 88 / 88 | 197 / 197 | – / – | – / – | – / – | – / – | – / – | – / – |
| Return descriptor | 29 / 29 | 88 / 88 | 197 / 197 | – / – | 96 / 96 | 29 / 29 | 994 / 994 | 678 / 678 | 587 / 587 |
| Read d.value | 29 / 29 | 88 / 88 | 197 / 197 | – / – | 96 / 96 | 29 / 29 | 994 / 994 | 678 / 678 | 587 / 587 |
| Read d.get | 29 / 29 | 88 / 88 | 197 / 197 | – / – | 96 / 96 | 29 / 29 | 41,421 / 994 | 41,105 / 678 | 41,014 / 587 |
| Embedder guard | 56 / 56 | 88 / 88 | 479 / 479 | 358 / 358 | 191 / 191 | 59 / 59 | 1,018 / 1,018 | 695 / 695 | 594 / 594 |

### Fast paths and observable behavior

- Both front ends preserve callee and argument evaluation order. A spelling or promotion observation selects a potential intrinsic. A code-table identity check validates the resolved function. The specialized `.call` case additionally verifies the resolved Function.prototype.call and the query it would invoke. A replacement, bound wrapper, or unexpected receiver takes its original call with the saved receiver and evaluated arguments. A bytecode site selected by method name checks that identity on each call. An unrecognized captured spelling still reaches the optimized builtin body. Promoted code can also select a site from the previously observed intrinsic. The general call-forwarding work on `agent/brand-calls` can enter these same builtin bodies with its resolved target and evaluated operands. This change specializes only the two prototype predicates behind `.call`.
- A linked literal supplies its canonical integer key. The normal string argument can be constructed on demand if the operation falls back. An immutable runtime string can reuse an identity hint. The last two static literal wrappers can reuse their positive canonical names. A short flat runtime string can reuse the existing single-entry text hint. An uncached string still goes through canonical resolution. Distinct strings with the same text can take different paths to the same key. The ordinary receiver guard checks the Wasm Object type and its empty internal payload before using its map.
- On a compact object a cached shape ID and canonical name identify either the slot or absence. Shape transitions cover additions, deletions and attribute changes. Values remain mutable, so returning a descriptor reads the live slot and flags. On a different compact key, a clear bit in the immutable layout’s key filter proves absence and preserves the warmed slot. A set bit requires an exact lookup. A dictionary hint is accepted only for a currently occupied slot with the exact key. Misses run the dictionary’s own index and local-name translation. Membership checks follow the current prototype after an own miss. A specialized plain prefix can restart on the general operation before any trap or user coercion has run.
- A dense array with no named override map can answer using its live length, cell and hole marker. The descriptor synthesizes the frozen/sealed flags. A real Function uses its existing lazy own-property implementation, including the initial name and deferred prototype. Callable proxies decline before looking through them. Other exotic payloads, array overrides, typed arrays, arguments, namespaces, primitives, symbols and object keys retain the normal conversion, internal-method and exception paths. In particular `Object.hasOwn(null,key)` checks the receiver first, whereas the prototype method converts its key first.
- Reflection maintains two ordinary layouts in the standard property order, data (`value, writable, enumerable, configurable`) and accessor (`get, set, enumerable, configurable`). Each escaping result receives a fresh object and fresh values storage, with the called intrinsic’s realm prototype. Both the normal and lazy-Browser descriptor constructors use these layouts. Internal lazy data properties retain their resolution path. Page code can change a result, retain it, or pass it to defineProperty independently of the source.
- A restricted two-statement function can keep a private descriptor snapshot across its return expression. The compiler accepts an identifier receiver and an identifier or string-literal key, a simple callee, and an immediately returned `d.value` or `d.get`, optionally guarded by the undefined ternary. It also accepts the conjunction in the embedder’s guard. It reads all live callee values at their original points. If the presence function has changed it materializes the snapshot before passing it to that function, observes descriptor mutations, and preserves a falsy non-Boolean return. It checks inherited fields at the actual read. An unmatched function body uses the ordinary fresh result.

## Matched receiver and key matrix

Each cell gives **promoted before → after / interpreted before → after**. The control row shows total instructions. Other rows subtract the control for that column. Add it back for totals. The cases use one loop with callback parameters `o,k`. Literal keys are in the callback source. The variable holds the result of joining strings before timing. Setup, linking, warm-up and counter reads are outside the sampled loop. Three warmed batches of 8,192 operations provide each median. Allocation rows include collections when they occur.

### Compact record with two fields. The hit is k.

| Operation | Hit, literal | Hit, variable | Miss, literal | Miss, variable |
| --- | ---: | ---: | ---: | ---: |
| Callback control | 536 → 536 / 1,694 → 1,691 | 536 → 536 / 1,694 → 1,755 | 536 → 536 / 1,758 → 1,755 | 536 → 536 / 1,694 → 1,691 |
| Object.hasOwn | 1,009 → 182 / 1,461 → 564 | 936 → 201 / 1,338 → 573 | 1,060 → 182 / 1,448 → 498 | 944 → 201 / 1,347 → 700 |
| o.hasOwnProperty | 425 → 242 / 828 → 526 | 448 → 260 / 721 → 599 | 495 → 242 / 887 → 525 | 460 → 260 / 733 → 597 |
| Object.prototype.hasOwnProperty.call | 1,409 → 514 / 1,934 → 1,117 | 1,432 → 533 / 1,891 → 1,061 | 1,479 → 512 / 1,993 → 986 | 1,444 → 531 / 1,904 → 1,188 |
| has.call | 1,182 → 287 / 1,648 → 767 | 1,205 → 306 / 1,541 → 840 | 1,252 → 285 / 1,707 → 766 | 1,217 → 304 / 1,553 → 838 |
| in | 280 → 116 / 494 → 255 | 300 → 214 / 451 → 237 | 373 → 228 / 576 → 238 | 335 → 300 / 487 → 452 |
| propertyIsEnumerable | 1,039 → 246 / 1,425 → 548 | 1,031 → 264 / 1,303 → 621 | 1,345 → 243 / 1,668 → 527 | 1,229 → 261 / 1,502 → 599 |
| Return descriptor | 1,546 → 418 / 1,971 → 1,115 | 1,474 → 370 / 1,849 → 931 | 841 → 153 / 1,211 → 922 | 725 → 168 / 1,110 → 755 |
| Read d.value | 1,641 → 236 / 3,578 → 2,039 | 1,566 → 421 / 3,470 → 2,104 | 924 → 186 / 2,762 → 1,897 | 806 → 362 / 2,674 → 2,092 |
| Read d.get | 1,954 → 285 / 3,911 → 2,101 | 1,880 → 476 / 3,804 → 2,166 | 924 → 184 / 2,762 → 1,897 | 806 → 363 / 2,674 → 2,092 |

### Dictionary with the same fields plus a 65-unit local key. The hit is k.

| Operation | Hit, literal | Hit, variable | Miss, literal | Miss, variable |
| --- | ---: | ---: | ---: | ---: |
| Callback control | 536 → 536 / 1,694 → 1,691 | 536 → 536 / 1,694 → 1,691 | 536 → 536 / 1,694 → 1,691 | 536 → 536 / 1,694 → 1,691 |
| Object.hasOwn | 1,096 → 230 / 1,549 → 634 | 1,023 → 332 / 1,361 → 641 | 1,196 → 211 / 1,649 → 596 | 1,080 → 292 / 1,418 → 668 |
| o.hasOwnProperty | 895 → 338 / 1,328 → 975 | 937 → 438 / 1,239 → 1,066 | 932 → 317 / 1,418 → 1,021 | 897 → 397 / 1,199 → 1,093 |
| Object.prototype.hasOwnProperty.call | 1,464 → 583 / 1,990 → 1,122 | 1,487 → 664 / 1,882 → 1,129 | 1,501 → 560 / 2,080 → 1,103 | 1,466 → 641 / 1,861 → 1,175 |
| has.call | 1,237 → 356 / 1,704 → 772 | 1,260 → 437 / 1,596 → 844 | 1,274 → 333 / 1,794 → 818 | 1,239 → 414 / 1,575 → 890 |
| in | 424 → 120 / 639 → 260 | 444 → 279 / 531 → 366 | 387 → 280 / 655 → 355 | 349 → 339 / 436 → 426 |
| propertyIsEnumerable | 1,457 → 352 / 1,874 → 998 | 1,384 → 432 / 1,686 → 1,070 | 2,254 → 319 / 2,671 → 1,023 | 2,138 → 399 / 2,440 → 1,095 |
| Return descriptor | 1,856 → 622 / 2,279 → 1,186 | 1,783 → 688 / 2,156 → 1,066 | 1,223 → 392 / 1,658 → 1,007 | 1,107 → 458 / 1,427 → 710 |
| Read d.value | 1,950 → 415 / 3,888 → 2,112 | 1,876 → 431 / 3,778 → 2,240 | 1,306 → 379 / 3,209 → 1,984 | 1,188 → 395 / 3,057 → 2,113 |
| Read d.get | 2,264 → 467 / 4,221 → 2,174 | 2,189 → 486 / 4,112 → 2,302 | 1,306 → 378 / 3,209 → 1,984 | 1,188 → 396 / 3,057 → 2,113 |

### Dense array. Index 0 exists and index 5 is outside the length.

| Operation | Hit, literal | Hit, variable | Miss, literal | Miss, variable |
| --- | ---: | ---: | ---: | ---: |
| Callback control | 536 → 536 / 1,694 → 1,691 | 536 → 536 / 1,694 → 1,691 | 536 → 536 / 1,694 → 1,691 | 536 → 536 / 1,694 → 1,691 |
| Object.hasOwn | 1,063 → 462 / 1,517 → 642 | 990 → 535 / 1,328 → 720 | 1,393 → 588 / 1,847 → 768 | 1,320 → 661 / 1,658 → 846 |
| o.hasOwnProperty | 1,530 → 1,081 / 2,004 → 1,226 | 1,457 → 1,153 / 1,816 → 1,304 | 1,860 → 1,207 / 2,335 → 1,352 | 1,787 → 1,279 / 2,146 → 1,430 |
| Object.prototype.hasOwnProperty.call | 1,978 → 822 / 2,488 → 1,130 | 1,905 → 895 / 2,300 → 1,208 | 2,308 → 948 / 2,819 → 1,256 | 2,235 → 1,021 / 2,630 → 1,334 |
| has.call | 1,751 → 595 / 2,202 → 845 | 1,678 → 668 / 2,014 → 923 | 2,081 → 721 / 2,533 → 971 | 2,008 → 794 / 2,344 → 1,049 |
| in | 832 → 827 / 1,031 → 902 | 751 → 720 / 838 → 807 | 2,147 → 2,070 / 2,347 → 2,145 | 2,066 → 1,963 / 2,153 → 2,050 |
| propertyIsEnumerable | 3,209 → 1,160 / 3,677 → 1,303 | 3,137 → 1,232 / 3,555 → 1,381 | 2,311 → 1,286 / 2,786 → 1,429 | 2,238 → 1,358 / 2,597 → 1,507 |
| Return descriptor | 2,033 → 693 / 2,454 → 1,195 | 1,961 → 766 / 2,331 → 1,067 | 1,252 → 583 / 1,688 → 1,114 | 1,179 → 655 / 1,499 → 905 |
| Read d.value | 2,128 → 534 / 4,062 → 2,159 | 2,054 → 567 / 3,954 → 2,296 | 1,335 → 602 / 3,240 → 2,204 | 1,260 → 635 / 3,131 → 2,342 |
| Read d.get | 2,441 → 586 / 4,395 → 2,222 | 2,367 → 622 / 4,288 → 2,358 | 1,335 → 601 / 3,239 → 2,204 | 1,260 → 636 / 3,131 → 2,342 |

### Array.prototype. The hit is its own indexOf method.

| Operation | Hit, literal | Hit, variable | Miss, literal | Miss, variable |
| --- | ---: | ---: | ---: | ---: |
| Callback control | 536 → 536 / 1,694 → 1,691 | 536 → 536 / 1,694 → 1,691 | 536 → 536 / 1,694 → 1,691 | 536 → 536 / 1,694 → 1,691 |
| Object.hasOwn | 1,052 → 182 / 1,506 → 565 | 936 → 201 / 1,274 → 637 | 1,152 → 182 / 1,606 → 563 | 1,036 → 201 / 1,374 → 635 |
| o.hasOwnProperty | 479 → 242 / 950 → 527 | 448 → 260 / 721 → 599 | 588 → 242 / 1,046 → 525 | 553 → 260 / 826 → 597 |
| Object.prototype.hasOwnProperty.call | 1,463 → 514 / 2,056 → 1,053 | 1,432 → 533 / 1,827 → 1,125 | 1,572 → 512 / 2,152 → 1,051 | 1,537 → 531 / 1,932 → 1,123 |
| has.call | 1,236 → 287 / 1,770 → 768 | 1,205 → 306 / 1,541 → 840 | 1,345 → 285 / 1,866 → 766 | 1,310 → 304 / 1,646 → 838 |
| in | 334 → 116 / 616 → 191 | 300 → 214 / 387 → 301 | 495 → 228 / 764 → 303 | 457 → 295 / 544 → 382 |
| propertyIsEnumerable | 1,085 → 254 / 1,475 → 553 | 969 → 272 / 1,309 → 625 | 1,528 → 243 / 1,917 → 527 | 1,412 → 261 / 1,685 → 599 |
| Return descriptor | 1,617 → 370 / 2,035 → 1,255 | 1,502 → 386 / 1,870 → 1,015 | 932 → 153 / 1,368 → 984 | 816 → 168 / 1,136 → 685 |
| Read d.value | 1,713 → 243 / 3,645 → 2,052 | 1,596 → 430 / 3,493 → 2,181 | 1,015 → 186 / 2,921 → 1,960 | 897 → 362 / 2,770 → 2,090 |
| Read d.get | 2,026 → 293 / 3,978 → 2,114 | 1,909 → 485 / 3,828 → 2,243 | 1,015 → 184 / 2,921 → 1,960 | 897 → 363 / 2,770 → 2,090 |

### Declared function. The hit is its name.

| Operation | Hit, literal | Hit, variable | Miss, literal | Miss, variable |
| --- | ---: | ---: | ---: | ---: |
| Callback control | 536 → 536 / 1,694 → 1,691 | 536 → 536 / 1,694 → 1,691 | 536 → 536 / 1,694 → 1,691 | 536 → 536 / 1,694 → 1,691 |
| Object.hasOwn | 1,177 → 572 / 1,632 → 819 | 1,061 → 645 / 1,466 → 897 | 1,318 → 712 / 1,773 → 892 | 1,202 → 785 / 1,540 → 970 |
| o.hasOwnProperty | 1,828 → 1,456 / 2,241 → 1,542 | 1,712 → 1,528 / 2,075 → 1,620 | 2,085 → 1,756 / 2,498 → 1,728 | 1,969 → 1,828 / 2,265 → 1,806 |
| Object.prototype.hasOwnProperty.call | 2,092 → 932 / 2,604 → 1,307 | 1,976 → 1,005 / 2,438 → 1,385 | 2,233 → 1,072 / 2,745 → 1,380 | 2,117 → 1,145 / 2,512 → 1,458 |
| has.call | 1,865 → 705 / 2,318 → 1,022 | 1,749 → 778 / 2,152 → 1,100 | 2,006 → 845 / 2,459 → 1,095 | 1,890 → 918 / 2,226 → 1,173 |
| in | 946 → 898 / 1,147 → 1,040 | 822 → 791 / 976 → 945 | 2,468 → 2,420 / 2,669 → 2,495 | 2,344 → 2,313 / 2,431 → 2,400 |
| propertyIsEnumerable | 1,689 → 1,466 / 2,102 → 1,550 | 1,573 → 1,538 / 1,936 → 1,628 | 2,560 → 1,760 / 2,973 → 1,730 | 2,444 → 1,832 / 2,740 → 1,808 |
| Return descriptor | 1,858 → 877 / 2,193 → 1,357 | 1,743 → 951 / 2,029 → 1,169 | 1,160 → 706 / 1,597 → 1,334 | 1,044 → 778 / 1,364 → 1,028 |
| Read d.value | 1,953 → 631 / 3,869 → 2,257 | 1,837 → 664 / 3,650 → 2,396 | 1,243 → 730 / 3,149 → 2,334 | 1,125 → 763 / 2,999 → 2,473 |
| Read d.get | 2,266 → 683 / 4,203 → 2,321 | 2,150 → 719 / 3,984 → 2,457 | 1,243 → 729 / 3,149 → 2,334 | 1,125 → 764 / 2,999 → 2,473 |

### Receiver-specific baseline stages

These figures record actual calls in the diagnostic runtime with literal operands. For each tier, lookup and conversion on an exotic receiver can invoke several of these stages. `d.get` on a data descriptor is a missing field read. The accessor probe below separately returns an actual getter.

<details>
<summary>dict hit and miss</summary>

| Operation | ToPropertyKey | Name resolution | Index parsing | Proxy check | Map lookup | Compact slot | Full reflection | Result construction |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| hit Object.hasOwn | 197 / 197 | 96 / 96 | – / – | 26 / 26 | 111 / 111 | – / – | – / – | – / – |
| hit o.hasOwnProperty | – / – | 69 / 85 | – / – | – / – | 80 / 80 | – / – | – / – | – / – |
| hit Object.prototype.hasOwnProperty.call | – / – | 69 / 85 | – / – | – / – | 80 / 80 | – / – | – / – | – / – |
| hit has.call | – / – | 69 / 85 | – / – | – / – | 80 / 80 | – / – | – / – | – / – |
| hit in | – / – | – / – | – / – | – / – | – / – | – / – | – / – | – / – |
| hit propertyIsEnumerable | 197 / 197 | – / – | – / – | 24 / 24 | 406 / 406 | – / – | – / – | – / – |
| hit Return descriptor | 197 / 197 | – / – | – / – | 26 / 26 | 431 / 431 | – / – | 1,299 / 1,299 | 679 / 679 |
| hit Read d.value | 197 / 197 | – / – | – / – | 26 / 26 | 431 / 431 | – / – | 1,314 / 1,299 | 694 / 679 |
| hit Read d.get | 197 / 197 | – / – | – / – | 26 / 26 | 431 / 431 | – / – | 1,299 / 1,299 | 679 / 679 |
| miss Object.hasOwn | 240 / 240 | 96 / 96 | – / – | 26 / 26 | 168 / 168 | – / – | – / – | – / – |
| miss o.hasOwnProperty | – / – | 127 / 196 | – / – | – / – | 59 / 59 | – / – | – / – | – / – |
| miss Object.prototype.hasOwnProperty.call | – / – | 127 / 196 | – / – | – / – | 59 / 59 | – / – | – / – | – / – |
| miss has.call | – / – | 127 / 196 | – / – | – / – | 59 / 59 | – / – | – / – | – / – |
| miss in | – / – | – / – | – / – | – / – | – / – | – / – | – / – | – / – |
| miss propertyIsEnumerable | 240 / 240 | – / – | – / – | 50 / 50 | 952 / 952 | – / – | 687 / 687 | – / – |
| miss Return descriptor | 240 / 240 | – / – | – / – | 26 / 26 | 489 / 489 | – / – | 686 / 686 | – / – |
| miss Read d.value | 240 / 240 | – / – | – / – | 26 / 26 | 489 / 489 | – / – | 686 / 686 | – / – |
| miss Read d.get | 240 / 240 | – / – | – / – | 26 / 26 | 489 / 489 | – / – | 686 / 686 | – / – |

</details>

<details>
<summary>array hit and miss</summary>

| Operation | ToPropertyKey | Name resolution | Index parsing | Proxy check | Map lookup | Compact slot | Full reflection | Result construction |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| hit Object.hasOwn | 197 / 197 | 96 / 96 | 121 / 121 | 23 / 23 | – / – | – / – | – / – | – / – |
| hit o.hasOwnProperty | 197 / 197 | 96 / 96 | 121 / 121 | 23 / 23 | – / – | – / – | – / – | – / – |
| hit Object.prototype.hasOwnProperty.call | 197 / 197 | 96 / 96 | 121 / 121 | 23 / 23 | – / – | – / – | – / – | – / – |
| hit has.call | 197 / 197 | 96 / 96 | 121 / 121 | 23 / 23 | – / – | – / – | – / – | – / – |
| hit in | – / – | 96 / 96 | 121 / 121 | 46 / 46 | – / – | – / – | – / – | – / – |
| hit propertyIsEnumerable | 197 / 197 | 96 / 96 | 121 / 121 | 43 / 43 | 660 / 660 | – / – | 1,482 / 1,482 | 680 / 680 |
| hit Return descriptor | 197 / 197 | 96 / 96 | 121 / 121 | 23 / 23 | 343 / 343 | – / – | 1,481 / 1,481 | 680 / 680 |
| hit Read d.value | 197 / 197 | 96 / 96 | 121 / 121 | 23 / 23 | 343 / 343 | – / – | 1,481 / 1,481 | 680 / 680 |
| hit Read d.get | 197 / 197 | 96 / 96 | 121 / 121 | 23 / 23 | 343 / 343 | – / – | 1,481 / 1,481 | 680 / 680 |
| miss Object.hasOwn | 197 / 197 | 96 / 96 | 121 / 121 | 23 / 23 | 343 / 343 | – / – | – / – | – / – |
| miss o.hasOwnProperty | 197 / 197 | 96 / 96 | 121 / 121 | 23 / 23 | 343 / 343 | – / – | – / – | – / – |
| miss Object.prototype.hasOwnProperty.call | 197 / 197 | 96 / 96 | 121 / 121 | 23 / 23 | 343 / 343 | – / – | – / – | – / – |
| miss has.call | 197 / 197 | 96 / 96 | 121 / 121 | 23 / 23 | 343 / 343 | – / – | – / – | – / – |
| miss in | – / – | 288 / 288 | 121 / 121 | 150 / 150 | 343 / 343 | 148 / 148 | – / – | – / – |
| miss propertyIsEnumerable | 197 / 197 | 96 / 96 | 121 / 121 | 44 / 44 | 661 / 661 | – / – | 768 / 768 | – / – |
| miss Return descriptor | 197 / 197 | 96 / 96 | 121 / 121 | 23 / 23 | 343 / 343 | – / – | 767 / 767 | – / – |
| miss Read d.value | 197 / 197 | 96 / 96 | 121 / 121 | 23 / 23 | 343 / 343 | – / – | 767 / 767 | – / – |
| miss Read d.get | 197 / 197 | 96 / 96 | 121 / 121 | 23 / 23 | 343 / 343 | – / – | 767 / 767 | – / – |

</details>

<details>
<summary>prototype hit and miss</summary>

| Operation | ToPropertyKey | Name resolution | Index parsing | Proxy check | Map lookup | Compact slot | Full reflection | Result construction |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| hit Object.hasOwn | 240 / 240 | 96 / 96 | – / – | 26 / 26 | – / – | 31 / 31 | – / – | – / – |
| hit o.hasOwnProperty | – / – | 123 / 205 | – / – | – / – | – / – | 30 / 30 | – / – | – / – |
| hit Object.prototype.hasOwnProperty.call | – / – | 123 / 205 | – / – | – / – | – / – | 30 / 30 | – / – | – / – |
| hit has.call | – / – | 123 / 205 | – / – | – / – | – / – | 30 / 30 | – / – | – / – |
| hit in | – / – | – / – | – / – | – / – | – / – | – / – | – / – | – / – |
| hit propertyIsEnumerable | 240 / 240 | – / – | – / – | 24 / 24 | 406 / 406 | – / – | – / – | – / – |
| hit Return descriptor | 240 / 240 | 96 / 96 | – / – | 26 / 26 | – / – | 29 / 29 | 1,013 / 1,013 | 692 / 692 |
| hit Read d.value | 240 / 240 | 96 / 96 | – / – | 26 / 26 | – / – | 29 / 29 | 1,013 / 1,013 | 692 / 692 |
| hit Read d.get | 240 / 240 | 96 / 96 | – / – | 26 / 26 | – / – | 29 / 29 | 1,013 / 1,013 | 692 / 692 |
| miss Object.hasOwn | 240 / 240 | 96 / 96 | – / – | 26 / 26 | – / – | 130 / 130 | – / – | – / – |
| miss o.hasOwnProperty | – / – | 127 / 196 | – / – | – / – | – / – | 129 / 129 | – / – | – / – |
| miss Object.prototype.hasOwnProperty.call | – / – | 127 / 196 | – / – | – / – | – / – | 129 / 129 | – / – | – / – |
| miss has.call | – / – | 127 / 196 | – / – | – / – | – / – | 129 / 129 | – / – | – / – |
| miss in | – / – | – / – | – / – | – / – | – / – | – / – | – / – | – / – |
| miss propertyIsEnumerable | 240 / 240 | 96 / 96 | – / – | 49 / 49 | 463 / 463 | 127 / 127 | 399 / 399 | – / – |
| miss Return descriptor | 240 / 240 | 96 / 96 | – / – | 26 / 26 | – / – | 127 / 127 | 398 / 398 | – / – |
| miss Read d.value | 240 / 240 | 96 / 96 | – / – | 26 / 26 | – / – | 127 / 127 | 398 / 398 | – / – |
| miss Read d.get | 240 / 240 | 96 / 96 | – / – | 26 / 26 | – / – | 127 / 127 | 398 / 398 | – / – |

</details>

<details>
<summary>function hit and miss</summary>

| Operation | ToPropertyKey | Name resolution | Index parsing | Proxy check | Map lookup | Compact slot | Full reflection | Result construction |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| hit Object.hasOwn | 240 / 240 | – / – | – / – | 26 / 26 | 315 / 315 | – / – | – / – | – / – |
| hit o.hasOwnProperty | 240 / 240 | – / – | – / – | 26 / 26 | 315 / 315 | – / – | – / – | – / – |
| hit Object.prototype.hasOwnProperty.call | 240 / 240 | – / – | – / – | 26 / 26 | 315 / 315 | – / – | – / – | – / – |
| hit has.call | 240 / 240 | – / – | – / – | 26 / 26 | 315 / 315 | – / – | – / – | – / – |
| hit in | – / – | – / – | – / – | 52 / 52 | 315 / 315 | – / – | – / – | – / – |
| hit propertyIsEnumerable | 240 / 240 | – / – | – / – | 24 / 24 | 290 / 290 | – / – | – / – | – / – |
| hit Return descriptor | 240 / 240 | – / – | – / – | 26 / 26 | 315 / 315 | – / – | 1,169 / 1,169 | 693 / 693 |
| hit Read d.value | 240 / 240 | – / – | – / – | 26 / 26 | 315 / 315 | – / – | 1,169 / 1,169 | 693 / 693 |
| hit Read d.get | 240 / 240 | – / – | – / – | 26 / 26 | 315 / 315 | – / – | 1,169 / 1,169 | 693 / 693 |
| miss Object.hasOwn | 240 / 240 | – / – | – / – | 26 / 26 | 456 / 456 | – / – | – / – | – / – |
| miss o.hasOwnProperty | 240 / 240 | – / – | – / – | 26 / 26 | 456 / 456 | – / – | – / – | – / – |
| miss Object.prototype.hasOwnProperty.call | 240 / 240 | – / – | – / – | 26 / 26 | 456 / 456 | – / – | – / – | – / – |
| miss has.call | 240 / 240 | – / – | – / – | 26 / 26 | 456 / 456 | – / – | – / – | – / – |
| miss in | – / – | 96 / 96 | – / – | 156 / 156 | 995 / 995 | 38 / 38 | – / – | – / – |
| miss propertyIsEnumerable | 240 / 240 | – / – | – / – | 50 / 50 | 886 / 886 | – / – | 626 / 626 | – / – |
| miss Return descriptor | 240 / 240 | – / – | – / – | 26 / 26 | 456 / 456 | – / – | 625 / 625 | – / – |
| miss Read d.value | 240 / 240 | – / – | – / – | 26 / 26 | 456 / 456 | – / – | 625 / 625 | – / – |
| miss Read d.get | 240 / 240 | – / – | – / – | 26 / 26 | 456 / 456 | – / – | 625 / 625 | – / – |

</details>

## Retention and bounds

Two layout references belong to the Store and point only at ordinary immutable property shapes already in its bounded transition table. They are populated independently on first use and released with the Store. The shared fallback hint uses three i32s. A fourth i32 carries the snapshot tag until the caller copies it into its activation, before further JS evaluation. The second static-key hint adds one reference and one i32 to the existing define-key cache. All eight new Wasm globals together use at most 128 bytes of 16-byte Wasmtime global slots. The extra reference can keep one immutable two-i32 StaticString wrapper alive (at most 32 GC bytes including header and alignment). Its offset points into the existing name data. Only successful canonical resolutions fill it. Another static fill replaces it and Store destruction releases it. There is no per-realm allocation or root to an application receiver.

Each selected compiled lookup site reserves one 32-byte linear-memory cell using the existing unit allocator. Its shape/key/slot occupy 12 bytes. An existing method read can also use its original cell. A bytecode query includes a 12-byte cell and ten bytes of operation/operand encoding before the existing call. A named bytecode membership probe uses a 12-byte cell and five bytes of opcode and name. Projection bytecodes use activation registers. Each linked site has one cell regardless of how many times it executes or how many receivers it sees. Retirement can release the unit instance and its GC roots. The shared linear arena is append-only, so linking additional distinct units can raise its high-water mark even after earlier units retire. These cells contain only integers. See [realm retention](realm-retention.md).

A full collection before and after retaining 10,000 results measured **80 bytes per data descriptor and 80 per accessor descriptor**, before and after in both tiers. The 48-byte object and 32-byte four-slot values array stay independently mutable. Construction saves transitions and temporary arrays. An eligible field projection needs neither allocation on its fast path.

## Remaining cost against the targets

The complete guard meets the promoted target at 458 instructions above its control. It still takes 1,809 above the interpreted control. The interpreter evaluates the captured bindings and conditional through multiple dispatches, moves the payload and tag through the activation registers, and returns through the callback. A bytecode operation combining ordinary binding reads, conditional branches and the checked field use would need a resumable slow path at each observable read.

A compact constant-name hit through public Object.hasOwn takes 182 extra promoted instructions. The other method forms still read the receiver’s live method. The long spelling reads three public links. Getting all four below 60 would require combining the binding and method loads with the layout proof in the caller, while validating every mutable intermediate link. Reusing the integer name reduces the extra work for a variable key, but the identity guard and dynamic argument read remain. Public Object.hasOwn on the variable takes 201 above control against the 120 target.

A fresh compact data descriptor on a literal hit takes about 418 above promoted control, against 300. The warmed intrinsic reads the live flags and allocates the fixed object and its values array. The medians include GC. Further reduction would require cheaper dispatch and allocation, or a compact object representation with four inline values and a compatible ordinary-property mutation path. A private literal-key value read takes 236 above control, against 120. It eliminates both allocations, but still resolves the capture, verifies the intrinsic and realm, and consumes its snapshot tag. Inlining the captured binding and tag use through the caller would address those remaining operations. Dynamic projections also need to recognize the key. The interpreted individual queries remain above the two-times targets.

The revised matrix brings every measured cell in both tiers to within one instruction of round three or below it. A direct variable-key dictionary miss takes 397 promoted instructions over control, down from 897 on round three and 990 on initial round four. Its hit takes 438, down from 937 and 963. The interpreted array and function descriptor misses are also below round three. The alternating-site and three-revision comparisons appear in the follow-up below.

The alternating-key sweep identified a different cost. A single static key hint missed on both keys and an absent key evicted the useful compact slot. Before the second literal hint and the layout filter check, eager native hasOwnProperty alternation took 553 instructions and variable-key membership took 346. The first implementation did better on the single-key compact native Object.hasOwn hit (128 above control). Keeping the second key and checking the layout filter makes that native helper larger. The final matched matrix above includes that tradeoff.

The isolated marker spike on the baseline compact promoted d.get is inside descriptor construction. Other callbacks which construct the same descriptor show the steady cost immediately above it. The total-cost matrix uses uninstrumented medians. Short marker batches expose occasional allocation and collection costs.

## Reproduction

The ignored Rust fixture is `realms::tests::name_workloads::own_query_cost`. Use `FERROSCRIPT_RETIRE_PROBE_FULL_ENGINE=1` and `FERROSCRIPT_TIER_THRESHOLD=2` or `inf` with the lib test filter `own_query_cost --ignored --nocapture`. Setting `FS_OWN_TRACE=1` in a test build adds the nested PMU markers. The fixture builds the classic scripts in the child realm, warms each callback, and roots 10,000 results for the heap measurement. The Node-oracle regression in `tests/js/own-property-queries.js` also checks retained snapshots, a prototype changed between the query and the field read, callable proxies, and replacement callees.

## Callee resolution and accessor results

A separate child-realm callback returns just the named operand or callee. Three rows return a real getter or its accessor descriptor. The getter body throws if invoked. Each callback ran six 8,192-call batches. The table subtracts the same driver’s control from the median of the last five page-thread samples. Returning the callee can compile differently from immediately invoking it, so these costs cannot be added to the other tables.

| Operand or operation | Promoted net instructions | Interpreted net instructions |
| --- | ---: | ---: |
| Callback control (total) | 643 → 643 | 1,716 → 1,713 |
| Receiver binding | 62 → 62 | 89 → 89 |
| Key binding | 62 → 62 | 89 → 89 |
| Public Object binding | 30 → 30 | 60 → 60 |
| `Object.hasOwn` | 258 → 258 | 320 → 320 |
| `o.hasOwnProperty` | 224 → 224 | 178 → 178 |
| `Object.prototype.hasOwnProperty.call` | 964 → 505 | 1,097 → 638 |
| `has.call` | 738 → 279 | 797 → 338 |
| `o.propertyIsEnumerable` | 224 → 224 | 178 → 178 |
| Captured descriptor reader | 62 → 62 | 89 → 89 |
| Read a real getter, literal key | 1,713 → 290 | 3,338 → 1,788 |
| Read a real getter, variable key | 1,690 → 533 | 3,311 → 2,000 |
| Return a fresh accessor descriptor | 1,625 → 519 | 2,096 → 1,231 |

## Warmed application workloads

Each repository application ran in its own child realm of a Browser Store. Setup ran once. One timed callback executed a complete workload iteration and drained asynchronous work to completion. The page-thread counter includes allocations and collections during that callback and excludes startup and compiler-worker instructions. The table reports the median of five batches after warm-up.

| Application | Promoted, M instructions | Change | Interpreted, M instructions | Change |
| --- | ---: | ---: | ---: | ---: |
| app-async | 186.1 → 186.1 | -0.01% | 276.2 → 276.1 | -0.05% |
| app-classes | 238.1 → 237.8 | -0.11% | 498.1 → 492.6 | -1.12% |
| app-eventloop | 335.3 → 329.8 | -1.65% | 791.5 → 786.7 | -0.61% |
| app-functional | 289.7 → 289.7 | +0.01% | 873.1 → 872.9 | -0.02% |
| app-generators | 1,235.1 → 1,235.1 | +0.00% | 1,285.7 → 1,285.8 | +0.01% |
| app-json | 960.7 → 960.6 | -0.01% | 1,297.4 → 1,285.0 | -0.96% |
| app-mapset | 464.7 → 464.7 | -0.00% | 1,211.6 → 1,210.5 | -0.09% |
| app-number | 683.5 → 683.5 | +0.00% | 2,004.0 → 2,002.0 | -0.10% |
| app-objects | 359.2 → 342.0 | -4.80% | 700.6 → 684.1 | -2.35% |
| app-proxy | 610.9 → 583.0 | -4.57% | 1,137.2 → 1,106.0 | -2.74% |
| app-templating | 305.0 → 305.5 | +0.16% | 439.3 → 439.6 | +0.06% |
| app-text | 644.6 → 644.4 | -0.03% | 1,271.9 → 1,271.5 | -0.03% |
| app-typedarray | 1,091.2 → 1,091.2 | +0.00% | 2,912.6 → 2,908.4 | -0.14% |
| app-vdom | 635.0 → 635.7 | +0.11% | 2,007.8 → 2,007.7 | -0.00% |

The promoted geometric mean change was -0.79%. The range was -4.80% on app-objects to +0.16% on app-templating.

The interpreted geometric mean change was -0.59%. The range was -2.74% on app-proxy to +0.06% on app-templating.

## First-use application runs

The CLI also ran each application and its checksum in both tiers. Both a zero-iteration script and a two-iteration script first warmed the disk cache. Subtracting their process-wide user instruction counts and dividing by two includes compilation first triggered during the workload, including compiler-worker instructions. Time is the mean inside the two work iterations. These are single matched process samples. Startup scheduling and first-use promotion make them noisier than the warmed page-thread medians above. All 28 before/after digest pairs matched.

| Application | Promoted M instructions | Promoted ms | Interpreted M instructions | Interpreted ms |
| --- | ---: | ---: | ---: | ---: |
| app-async | 522.0 → 522.9 | 28.8 → 50.2 | 259.7 → 259.6 | 19.5 → 15.9 |
| app-classes | 572.5 → 545.5 | 42.9 → 38.8 | 449.3 → 448.5 | 24.1 → 24.9 |
| app-eventloop | 1,353.2 → 1,371.8 | 95.8 → 109.3 | 756.2 → 757.0 | 51.9 → 55.4 |
| app-functional | 750.4 → 694.6 | 39.5 → 59.5 | 872.9 → 872.7 | 46.3 → 48.7 |
| app-generators | 1,627.4 → 1,692.2 | 111.9 → 113.0 | 1,243.4 → 1,243.6 | 72.5 → 72.8 |
| app-json | 721.7 → 1,023.5 | 46.3 → 59.0 | 1,457.7 → 1,445.4 | 78.6 → 86.6 |
| app-mapset | 1,384.8 → 1,344.2 | 62.3 → 72.1 | 1,090.5 → 1,089.5 | 53.3 → 58.5 |
| app-number | 1,639.9 → 1,248.7 | 70.1 → 67.4 | 1,942.7 → 1,940.5 | 93.5 → 96.5 |
| app-objects | 1,271.5 → 974.2 | 68.1 → 78.7 | 638.7 → 636.3 | 34.0 → 36.0 |
| app-proxy | 785.9 → 585.7 | 47.6 → 39.5 | 1,115.6 → 1,090.9 | 69.6 → 65.8 |
| app-templating | 851.2 → 849.8 | 17.3 → 17.4 | 1,770.9 → 1,769.9 | 24.2 → 36.1 |
| app-text | 1,089.2 → 1,128.6 | 47.7 → 52.2 | 1,196.9 → 1,196.7 | 65.3 → 61.8 |
| app-typedarray | 1,900.1 → 2,269.2 | 84.4 → 107.3 | 3,086.6 → 3,082.7 | 129.3 → 132.1 |
| app-vdom | 2,222.0 → 2,227.6 | 153.9 → 151.6 | 1,943.5 → 1,943.2 | 101.1 → 109.6 |

The first matched CLI pair showed sizable promoted instruction increases on app-json and app-typedarray. Three additional interleaved pairs with warm disk caches gave the following process-wide counts in millions per iteration. The JSON first-use increase reproduced across all three pairs under the default worker schedule. The warmed page-thread counts for both workloads changed by at most 0.01% in promoted code.

| Workload | Three runs on round three, M | Three runs on the candidate, M |
| --- | ---: | ---: |
| app-json | 933, 943, 944 | 1,256, 1,274, 1,269 |
| app-typedarray | 1,897, 1,898, 2,012 | 2,025, 1,910, 2,025 |

Repeating those three pairs with `FERROSCRIPT_TIER_DETERMINISTIC=1` and `FERROSCRIPT_TIER_SETTLE_MS=1000` gave 916 M → 916 M on app-json and 1,897 M → 1,910 M on app-typedarray in every pair, rounded to millions. A separate JSON trace under the default schedule installed seven batches in the two-iteration baseline process and six in the candidate. Both zero-iteration controls installed three. This identifies first-use promotion scheduling as material to the JSON result. The default-schedule increase is a real cost for the measured short CLI run.

## Repository Object builtin sweep

The repository sweep subtracts startup and the matched base loop. Its native CLI runs eagerly. Its interpreter uses an infinite promotion threshold. All 104 result digests matched round three.

| Sweep operation | Eager native instructions/op | Interpreter instructions/op |
| --- | ---: | ---: |
| object.keys | 807 → 807 | 1,104 → 1,103 |
| object.values | 960 → 960 | 1,257 → 1,256 |
| object.entries | 1,573 → 1,573 | 1,871 → 1,870 |
| object.fromEntries | 5,792 → 5,792 | 6,090 → 6,089 |
| object.assign | 2,283 → 2,283 | 2,716 → 2,715 |
| object.assign-2-sources | 3,267 → 3,267 | 3,980 → 3,980 |
| object.create-proto | 150 → 150 | 490 → 490 |
| object.create-null | 205 → 205 | 467 → 467 |
| object.create-descriptors | 1,367 → 1,367 | 2,653 → 2,655 |
| object.defineProperty-value | 1,826 → 1,827 | 2,792 → 2,791 |
| object.defineProperty-getter | 3,287 → 3,287 | 4,557 → 4,581 |
| object.defineProperties | 811 → 811 | 1,769 → 1,771 |
| object.getOwnPropertyNames | 867 → 867 | 1,164 → 1,163 |
| object.getOwnPropertyDescriptor | 1,723 → 316 | 2,110 → 742 |
| object.getOwnPropertyDescriptors | 8,705 → 5,872 | 9,003 → 6,169 |
| object.getOwnPropertySymbols | 660 → 660 | 958 → 957 |
| object.getPrototypeOf | 520 → 520 | 817 → 816 |
| object.setPrototypeOf | 1,379 → 1,379 | 1,958 → 1,957 |
| object.freeze | 1,315 → 1,315 | 2,356 → 2,244 |
| object.isFrozen | 530 → 530 | 827 → 826 |
| object.seal | 1,314 → 1,313 | 2,353 → 2,242 |
| object.isSealed | 528 → 528 | 825 → 824 |
| object.preventExtensions | 836 → 836 | 1,373 → 1,373 |
| object.hasOwn | 984 → 183 | 1,321 → 698 |
| object.hasOwnProperty | 406 → 254 | 638 → 560 |
| object.propertyIsEnumerable | 1,011 → 225 | 1,314 → 470 |
| object.is | 528 → 528 | 962 → 961 |
| object.literal-3 | 282 → 282 | 929 → 929 |
| object.literal-computed-key | 817 → 807 | 1,043 → 1,033 |
| object.literal-getter | 2,333 → 2,333 | 4,278 → 4,281 |
| object.getter-read | 506 → 506 | 1,158 → 1,158 |
| object.setter-write | 1,187 → 1,187 | 1,945 → 1,946 |
| object.spread | 837 → 837 | 1,009 → 1,009 |
| object.spread-plus | 995 → 995 | 1,212 → 1,212 |
| object.rest | 1,940 → 1,940 | 2,767 → 2,766 |
| object.destructure-3 | 383 → 383 | 843 → 840 |
| object.delete | 1,126 → 1,126 | 617 → 619 |
| object.in-literal-key | 266 → 99 | 428 → 140 |
| object.in-variable-key | 285 → 241 | 396 → 337 |
| object.for-in-5 | 1,180 → 1,180 | 15,547 → 15,547 |
| object.for-in-inherited | 15,990 → 15,990 | 17,209 → 17,209 |
| object.optional-chain-hit | 119 → 119 | 163 → 164 |
| object.optional-chain-miss | 35 → 35 | 93 → 95 |
| object.optional-call | 194 → 194 | 313 → 315 |
| object.computed-read | 285 → 285 | 400 → 399 |
| object.computed-write | 384 → 384 | 475 → 473 |
| object.integer-keys-enumerate | 790 → 790 | 1,087 → 1,086 |
| object.dictionary-50-read | 489 → 489 | 595 → 594 |
| object.toString | 1,355 → 1,196 | 1,714 → 1,692 |
| object.valueOf-coercion | 1,065 → 1,065 | 1,721 → 1,721 |
| object.toString-coercion | 2,292 → 2,292 | 3,000 → 3,000 |
| object.megamorphic-8 | 292 → 292 | 332 → 332 |

## Zoo gates and validation

| Zoo | Instructions vs 9be0 | Score vs 9be0 | Wasm vs 9be0 | Instructions vs round 3 | Score vs round 3 | Wasm vs round 3 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| raytrace | -0.8% | -1.4% | +0.2% | -0.7% | +1.0% | +0.2% |
| richards | 0.0% | -0.1% | +0.3% | 0.0% | -2.4% | +0.2% |
| navier-stokes | 0.0% | +0.1% | +0.3% | 0.0% | -0.9% | +0.2% |
| deltablue | +0.1% | -0.9% | +0.3% | +0.1% | -1.4% | +0.2% |
| splay | -0.2% | -1.1% | +0.4% | -0.2% | -1.9% | +0.3% |
| crypto | 0.0% | +0.1% | +0.2% | 0.0% | +2.3% | +0.2% |

Against `9be0ce70`, 54 of 54 gate comparisons passed. Minimal Wasm changed from 1,055,405 to 1,059,376 bytes.

Against `23588bb8`, 54 of 54 gate comparisons passed. Minimal Wasm changed from 1,055,811 to 1,059,376 bytes.


The initial round-four runtime passed 913 JavaScript regressions, 715 library tests and 29 CLI tests. Both encode-checked interpreter corpus runs passed all 1,826 cases. Threshold 2 compiled 9,782 times and threshold infinity compiled zero times. The branch check passed.

## First-use promotion and dictionary follow-up

The two short-run increases had different immediate causes. JSON paid for a fresh three-function compilation that finished after the last useful guest poll. Typedarray replayed a smaller five-batch compilation history that left two functions interpreted in the second iteration. Both behaviors can be reproduced on round three and on the revised engine. The CLI instruction counter includes its compiler threads. A page-thread counter excludes that work but still counts time spent executing interpreted bodies while native code is unavailable.

### Which functions ran late

- **JSON.** The first six installed groups in the original traces held the same functions and emitted the same byte counts. Group seven held `summarize` (ID 18), the event-to-record projection passed to `map` (22), and `__bench.run` (24). It was **30,684 Wasm bytes** and **53,248 bytes of mapped native text**. Round three could load this grouping from its private cache. The original slow run generated its Wasm after the sixth installation. Its eventual disk index also contained a **31,422-byte** grouping with checksum function `mix` (8) in the same batch. The index is learned across runs, so its final contents alone cannot say what was installed during a particular earlier call.
- **Heat and installation.** With the three-function group available, a traced default round-three run reached heat 2 in function 22 on host crossing 209. It dispatched the cached group on 210 and installed it at the entry poll of `mix` (8) on 226. Linking took 0.10 ms. With only the six earlier groups recorded, the revised engine reached heat 2 in 22, 24 and 18 on crossings 188, 189 and 190. It dispatched on 190. Checksum functions 8 and 9 reached heat 2 on 191 and 210. The worker spent 19.1 ms of thread CPU in the frontend and 39.6 ms in native compilation and publication. The guest finished without installing it. Crossings are scheduler events and vary between runs, but the effective threshold and the function entries needed to reach it agree. Neither application's JS has an own-query call site. JSON uses ordinary enumeration.
- **Typedarray.** Four groups match across the original caches. The last group was either `boxBlur, histogramEqualize, transpose, readRecords, utf8Decode` (IDs 11, 12, 14, 18, 19, **23,806 bytes**), or the first three of those (**18,990 bytes**). With deterministic promotion, heat 2 in 11 dispatches the recorded group on crossing 5. Both install at entry to 12. In the smaller history, 18 and 19 individually cross the same threshold on crossings 6 and 7. Their pending batch has no installation before the workload ends. The larger history already supplied those two bodies. Deterministic scheduling synchronizes eligible worker requests and installs, but it **does replay the existing source-specific disk index**.
- **Branch cost removed.** The initial optimization also walked every compiled function's instruction tree solely to discover intrinsic query calls. Units without those calls paid this frontend cost. Query discovery now shares the caller-size walk already required for object intrinsics. Placed read-site accounting includes query-method, projection and membership sites, so their cells occupy disjoint ranges. There is no change to promotion policy, threshold or disk format.

### Own-query execution

A promoted predicate checks the live callee and the ordinary receiver once. It branches on the receiver’s current shape pointer. A shared layout uses the site's shape, name and slot. A dictionary goes directly to its own index with the resolved name, including its existing validated miss and local-key translation paths. A dictionary receiver can also reuse the cached slot on its current immediate prototype after its own presence bits prove the method name absent. The holder, slot key and attributes are checked at the read. An own shadow, accessor, changed prototype or unexpected callee takes the normal path as necessary. Alternating shapes need no additional site state.

The reflective builtin now reads both arguments once. An array or function gets the existing indexed descriptor helper directly in the builtin's realm. A hole, unrecognized key, proxy or unsupported representation retains the general reflection path where required. This also covers interpreted calls that enter the builtin without a specialized site. These dispatch changes add zero bytes per receiver, interner, descriptor or site. The 10,000-object memory fixture still reports 80 bytes per escaping result in both tiers.

### Controlled first-use replay

I replayed the function-ID and source-batch lists from the original private caches on both engines. Each engine compiled its own native records. For JSON I also restored the first six index entries before each run to reproduce the observed fresh compilation. A separate replay restored the eventual four-function index including the checksum. The zero-iteration script had its own warm cache in each private directory. These controls isolate batch availability and membership independently of revision. Startup subtraction and promotion of the zero-iteration script can shift absolute values relative to the historical table.

Each total below is the median of three process-wide `instructions:u` measurements, in millions per iteration, subtracting the zero-iteration process. “Sync” uses `FERROSCRIPT_TIER_DETERMINISTIC=1` and a 1,000 ms settle interval. Tier 0 columns give **three independent sampled estimates**, in the same units. Each call chain is charged to the nearest guest activation, including its runtime helpers. A native callee under an interpreted caller is charged to native. Frames with no identifiable guest activation, including compiler workers, have a separate bucket. Profiles used frame pointers, a 16,000,019-instruction sampling period and rejected runs with throttling or lost samples. Sampling changes the default worker schedule. The tier breakdown describes its own runs.

| Workload and last group | Schedule | Round 3 total | Revised total | Round 3 tier 0 samples | Revised tier 0 samples |
| --- | ---: | ---: | ---: | ---: | ---: |
| json, group of three ready | default | 925 | 939 | 536, 536, 576 | 464, 616, 544 |
| json, group of three ready | sync | 802 | 802 | 256, 288, 256 | 280, 272, 272 |
| json, group of four ready | default | 938 | 938 | — | — |
| json, group of four ready | sync | 802 | 802 | — | — |
| json, six groups ready | default | 1,263 | 1,270 | 440, 560, 600 | 496, 480, 528 |
| json, six groups ready | sync | 1,175 | 1,176 | 528, 560, 544 | 576, 584, 536 |
| typedarray, five functions | default | 2,011 | 1,897 | 1,104, 1,192, 1,304 | 1,128, 1,208, 1,184 |
| typedarray, five functions | sync | 1,897 | 1,898 | 1,288, 1,304, 1,216 | 1,216, 1,216, 1,208 |
| typedarray, three functions | default | 2,023 | 2,024 | 1,128, 1,616, 1,248 | 1,096, 1,552, 1,496 |
| typedarray, three functions | sync | 1,908 | 1,910 | 1,264, 1,288, 1,304 | 1,264, 1,288, 1,240 |

In a timestamped six-group JSON replay on round three, the top-level guest return was at 182.4 ms and native completion at 263.6 ms. On the revised engine the guest returned at 454.2 ms and native compilation finished at 572.3 ms. These timestamps establish ordering within each run. The final two synchronized JSON profiles attributed about 800 M instructions per iteration to the guest thread with the native group ready on both revisions. With only six groups recorded, the guest accounted for 808–816 M on round three and 800 M on the revision. The tier worker accounted for the additional 360–368 M and 368–376 M, respectively. The CLI permits a bounded wait after the guest returns to finish caching code. Work completed during that wait counts in process instructions and cannot accelerate the completed turn.

For typedarray, changing **only** the last recorded membership on round three changes the deterministic count by 11 M. The same change on the revised engine costs 11 M. The remaining matched-history difference is under 0.1%. The sampled tier splits do not resolve a difference that small. I isolated the two members independently. Adding only `readRecords` to the three-function batch changes 1,908.3 M to 1,897.2 M on round three and 1,909.5 M to 1,898.4 M on the revision. Adding only `utf8Decode` gives 1,908.3 M and 1,909.5 M, respectively. The fixture reads 4,000 binary records and decodes an 11-byte string. The initially reported candidate, in the same synchronized replay, measures 1,898.5 M with five functions and 1,909.5 M with three.

### Compilation by batch

Each historical group was requested with its native record absent. A private cache retained the runtime and startup units. Times are median worker-thread CPU milliseconds from three cold compiles per group on round three and the revised engine, interleaved by revision. The last column gives one cold native compile on the initially reported round-four binary (`a0e2ddfe`). Its Wasm byte count matched the other two on every row. The native column includes native code generation, serialization and cache publication. An actual cache hit maps an existing module and does not incur these compile times. The original cached JSON clock/RNG/pick unit contained 7,850 bytes on both revisions. A forced synchronous cold replay can capture different call feedback at dispatch. I also compared the actual Wasm in the two historical private caches. Across the six common JSON groups, five code-section bytes differ. Across the four common typedarray groups, 37 differ. Every changed code byte is in an existing `i32.const` immediate. The opcode sequences and code-section lengths agree. The import sections differ across the two runtime builds.

| Workload | Local IDs | Members | Wasm B, round 3 → revised | Frontend ms | Native ms | Initial round 4 native ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| json | 1 7 10 | clock, seeded RNG, pick | 6,765 → 6,765 | 6.7 → 4.9 | 17.9 → 12.0 | 16.7 |
| json | 11 12 13 14 | money, Stamp, toJSON, makeRecord | 18,550 → 18,550 | 9.1 → 6.5 | 33.1 → 23.6 | 32.8 |
| json | 15 | replacer | 5,077 → 5,077 | 2.9 → 2.8 | 8.5 → 8.3 | 10.9 |
| json | 16 | reviver | 5,184 → 5,184 | 2.6 → 2.6 | 7.9 → 8.1 | 10.2 |
| json | 17 | countNodes | 7,297 → 7,297 | 3.0 → 3.1 | 9.3 → 9.7 | 14.2 |
| json | 19 20 21 | countries map, tag sort, event sort | 8,769 → 8,769 | 3.6 → 3.6 | 13.4 → 13.8 | 17.2 |
| json | 18 22 24 | summarize, event projection, run | 30,684 → 30,684 | 7.1 → 7.9 | 40.5 → 42.6 | 69.4 |
| json | 8 | checksum mix | 4,561 → 4,561 | 2.5 → 2.6 | 8.1 → 8.2 | 11.8 |
| json | 8 18 22 24 | mix, summarize, projection, run | 31,422 → 31,422 | 8.2 → 7.5 | 41.0 → 42.2 | 43.7 |
| typedarray | 1 7 | clock, seeded RNG | 5,013 → 5,013 | 6.8 → 4.7 | 11.3 → 11.5 | 11.6 |
| typedarray | 9 10 13 | grayscale, convolve, matmul | 11,420 → 11,420 | 6.7 → 5.1 | 26.0 → 20.2 | 24.4 |
| typedarray | 15 16 17 | murmur3, crc32, writeRecords | 12,811 → 12,811 | 7.2 → 4.6 | 30.7 → 19.5 | 26.7 |
| typedarray | 8 21 22 23 24 | hashBytes, run, map/filter/reduce | 28,141 → 28,141 | 11.7 → 7.8 | 48.8 → 31.3 | 45.4 |
| typedarray | 11 12 14 18 19 | boxBlur, histogramEqualize, transpose, readRecords, utf8Decode | 23,806 → 23,806 | 10.2 → 9.6 | 44.5 → 38.0 | 59.8 |
| typedarray | 11 12 14 | boxBlur, histogramEqualize, transpose | 18,990 → 18,990 | 11.3 → 8.5 | 42.2 → 32.5 | 39.9 |

### Dictionary, alternating-site and descriptor-miss costs

Instructions over each matched callback control. Triples show **round three → initial round four → revised**. Reruns of the round-three and initial round-four matrices reproduced all four disputed descriptor cells and all dictionary predicate cells exactly. Every control-adjusted cell on those two builds repeated within 0.1 instruction. The full receiver and key matrix above uses the revised results. `method` is `o.hasOwnProperty(k)` and `capturedCall` is `has.call(o,k)`.

| Tier | Receiver | Call | Hit literal | Hit variable | Miss literal | Miss variable |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| promoted | compact | method | 425 → 239 → 242 | 448 → 254 → 260 | 495 → 239 → 242 | 460 → 254 → 260 |
| promoted | compact | capturedCall | 1,182 → 281 → 287 | 1,205 → 297 → 306 | 1,252 → 279 → 285 | 1,217 → 295 → 304 |
| promoted | dict | method | 895 → 879 → 338 | 937 → 963 → 438 | 932 → 925 → 317 | 897 → 990 → 397 |
| promoted | dict | capturedCall | 1,237 → 518 → 356 | 1,260 → 584 → 437 | 1,274 → 564 → 333 | 1,239 → 630 → 414 |
| interpreted | compact | method | 828 → 522 → 526 | 721 → 594 → 599 | 887 → 521 → 525 | 733 → 592 → 597 |
| interpreted | compact | capturedCall | 1,648 → 763 → 767 | 1,541 → 835 → 840 | 1,707 → 762 → 766 | 1,553 → 833 → 838 |
| interpreted | dict | method | 1,328 → 971 → 975 | 1,239 → 1,061 → 1,066 | 1,418 → 1,017 → 1,021 | 1,199 → 1,088 → 1,093 |
| interpreted | dict | capturedCall | 1,704 → 768 → 772 | 1,596 → 839 → 844 | 1,794 → 814 → 818 | 1,575 → 885 → 890 |

At a single site alternating receivers each iteration, both objects have `k` and only the dictionary holds an additional 65-unit local key. The matched control includes the same dense-array selection. `static` is Object.hasOwn and `long` is Object.prototype.hasOwnProperty.call.

| Tier | Call | Hit literal | Hit variable | Miss literal | Miss variable |
| --- | ---: | ---: | ---: | ---: | ---: |
| promoted | static | 1,040 → 274 → 191 | 1,012 → 358 → 285 | 1,115 → 411 → 182 | 1,044 → 521 → 276 |
| promoted | method | 772 → 688 → 283 | 841 → 773 → 377 | 826 → 835 → 272 | 836 → 945 → 366 |
| promoted | long | 1,423 → 614 → 536 | 1,491 → 700 → 630 | 1,477 → 774 → 523 | 1,487 → 884 → 618 |
| promoted | captured | 1,196 → 386 → 308 | 1,264 → 472 → 402 | 1,249 → 546 → 295 | 1,259 → 656 → 390 |
| interpreted | static | 1,426 → 596 → 600 | 1,399 → 810 → 815 | 1,502 → 626 → 630 | 1,431 → 839 → 844 |
| interpreted | method | 1,182 → 916 → 920 | 1,236 → 1,129 → 1,134 | 1,288 → 955 → 959 | 1,230 → 1,168 → 1,173 |
| interpreted | long | 1,883 → 1,084 → 1,088 | 1,937 → 1,298 → 1,303 | 1,989 → 1,123 → 1,127 | 1,931 → 1,337 → 1,342 |
| interpreted | captured | 1,597 → 798 → 802 | 1,650 → 1,011 → 1,016 | 1,703 → 837 → 841 | 1,645 → 1,050 → 1,055 |

Returning the missing descriptor on the interpreter now reaches the indexed builtin directly.

| Receiver | Key | Round 3 | Initial round 4 | Revised |
| --- | ---: | ---: | ---: | ---: |
| array | constant | 1,688 | 1,709 | 1,114 |
| array | variable | 1,499 | 1,520 | 905 |
| function | constant | 1,597 | 1,618 | 1,334 |
| function | variable | 1,364 | 1,385 | 1,028 |

### Moving the end of the first run

The two binaries here are the production round-three reference (`23588bb8`) and the initially reported round-four revision (`a0e2ddfe`). Each size has a distinct script and private source cache. The same CPU ran three interleaved pairs per size under the default schedule. Each cell lists all three repetitions in millions of instructions per iteration. Total columns use the process counter. Tier 0 columns come from a separate interleaved series using the stack sampling method above. The checksum matched between revisions at every size. With ten iterations the original 35% JSON gap vanishes. The short run can still pay the full compilation cost on either revision. The typedarray values also depend on the groups learned for that particular script size.

| Workload | Iterations | Round 3 total | Initial round 4 total | Round 3 tier 0 | Initial round 4 tier 0 |
| --- | ---: | ---: | ---: | ---: | ---: |
| json | 1 | 1,221, 985, 1,015 | 566, 979, 1,041 | 640, 576, 608 | 704, 544, 592 |
| json | 2 | 996, 825, 974 | 1,223, 1,186, 990 | 608, 624, 568 | 600, 608, 552 |
| json | 3 | 943, 876, 881 | 945, 842, 873 | 363, 235, 405 | 624, 549, 565 |
| json | 5 | 849, 846, 863 | 883, 843, 863 | 256, 227, 240 | 342, 330, 208 |
| json | 10 | 831, 844, 827 | 828, 852, 826 | 174, 170, 168 | 165, 114, 174 |
| typedarray | 1 | 3,014, 2,448, 2,513 | 2,577, 2,406, 2,415 | 2,096, 1,936, 2,240 | 2,064, 1,856, 1,984 |
| typedarray | 2 | 2,011, 1,896, 1,898 | 1,878, 1,875, 1,881 | 1,504, 1,376, 1,296 | 1,320, 1,240, 1,288 |
| typedarray | 3 | 1,606, 1,605, 1,606 | 1,699, 1,696, 1,622 | 917, 912, 896 | 1,003, 816, 1,024 |
| typedarray | 5 | 1,396, 1,395, 1,396 | 1,446, 1,445, 1,448 | 637, 538, 589 | 688, 598, 637 |
| typedarray | 10 | 1,239, 1,239, 1,239 | 1,242, 1,243, 1,242 | 267, 270, 283 | 283, 266, 278 |

### Application rerun

Both binaries reran all fourteen fixtures. Warmed numbers are page-thread instructions in a Browser child realm, median of the last five of six executions. First-use numbers use the CLI default worker schedule for promoted runs, an infinite threshold for interpreted runs and a warm disk cache. They include any worker CPU and subtract the corresponding zero-iteration run. Times are the mean of the two measured JS iterations. All 28 CLI checksum pairs matched. Values are round three → revised.

| Application | Warmed promoted M | Warmed interp. M | First-use promoted M | First-use interp. M | First-use promoted ms | First-use interp. ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| app-async | 186.1 → 186.1 | 276.2 → 276.1 | 522.1 → 523.0 | 259.8 → 259.6 | 33.0 → 30.8 | 23.8 → 15.0 |
| app-classes | 238.1 → 237.8 | 498.1 → 492.6 | 543.0 → 573.4 | 449.3 → 448.5 | 42.0 → 38.7 | 25.1 → 24.1 |
| app-eventloop | 335.3 → 329.9 | 791.5 → 786.7 | 1,354.7 → 1,373.9 | 756.2 → 757.0 | 127.5 → 98.7 | 47.3 → 44.8 |
| app-functional | 289.7 → 289.7 | 873.1 → 872.9 | 608.1 → 739.8 | 872.9 → 872.7 | 51.7 → 43.7 | 61.6 → 46.1 |
| app-generators | 1,235.1 → 1,235.1 | 1,285.7 → 1,285.8 | 1,634.0 → 1,740.6 | 1,243.4 → 1,243.6 | 149.2 → 111.5 | 74.1 → 70.2 |
| app-json | 960.7 → 960.6 | 1,297.4 → 1,285.0 | 1,048.4 → 824.3 | 1,457.7 → 1,445.3 | 64.7 → 55.0 | 92.1 → 76.5 |
| app-mapset | 464.7 → 464.7 | 1,211.6 → 1,210.5 | 1,372.7 → 1,605.0 | 1,090.5 → 1,089.5 | 78.4 → 82.7 | 58.0 → 55.2 |
| app-number | 683.5 → 683.5 | 2,004.0 → 2,002.0 | 1,630.0 → 1,595.2 | 1,942.7 → 1,940.5 | 73.6 → 69.5 | 99.5 → 98.3 |
| app-objects | 359.2 → 342.5 | 700.6 → 684.2 | 1,198.6 → 1,284.1 | 638.7 → 636.5 | 77.0 → 70.7 | 37.5 → 34.1 |
| app-proxy | 610.9 → 583.1 | 1,137.2 → 1,106.0 | 775.5 → 752.4 | 1,115.7 → 1,090.9 | 47.4 → 37.7 | 72.7 → 62.2 |
| app-templating | 305.0 → 305.5 | 439.3 → 439.6 | 844.8 → 849.6 | 1,770.9 → 1,769.9 | 20.6 → 17.6 | 24.9 → 23.6 |
| app-text | 644.6 → 644.4 | 1,271.9 → 1,271.5 | 1,094.8 → 1,192.3 | 1,196.9 → 1,196.8 | 54.7 → 51.8 | 62.8 → 59.5 |
| app-typedarray | 1,091.2 → 1,091.2 | 2,912.6 → 2,908.4 | 1,896.0 → 2,013.3 | 3,086.6 → 3,082.7 | 107.8 → 86.9 | 140.1 → 130.8 |
| app-vdom | 635.0 → 635.7 | 2,007.8 → 2,007.7 | 1,009.6 → 1,951.8 | 1,943.5 → 1,943.2 | 63.6 → 136.8 | 124.6 → 99.0 |

Across the fourteen warmed applications the geometric mean changed by -0.78% promoted and -0.58% interpreted.

### Reproducing the promotion comparison

Assemble the original CLI inputs from `scripts/bench.py` using `assemble(workload, n)` for `n = 0, 1, 2, 3, 5, 10`. Keep the assembled text fixed for each size. Give each executable a private `FERROSCRIPT_CACHE_DIR`, run the zero and work scripts once, then measure both with the same CPU affinity and `perf stat -e instructions:u`. The reported first-use denominator is `(work - zero) / n`. Enable `FERROSCRIPT_TIER_STATS=1` in **separate** trace runs. The `tier-hot` event carries the local ID, effective threshold, heat and crossing. Match `tier-dispatch`, `tier-up-compile` or `tier-up-cached` and `tier-up-install` by ticket. The following `tier-poll` identifies the guest entry that accepted the installation. `FERROSCRIPT_LOAD_CPU=1` places top-level completion and worker completion on one process timeline.

To repeat the controlled comparison, initialize each revision's cache and use its own source-specific index filename. Only the two vectors in each index entry are inputs to this experiment. The source-batch vectors for JSON were `[1,7,10] [11,14,12,13] [15] [16] [17] [20,19,21]`, followed either by `[22,24,18] [8]` or `[22,24,18,8]`. For the fresh-compilation case, restore only the first six before each launch. For typedarray they were `[1,7] [9,10,13] [15,16,17] [8,22,23,24,21]`, followed by either `[11,12,14,18,19]` or `[11,12,14]`. On these fixtures each entry's function IDs are its sorted source-batch IDs. Use the index encoding in `src/units/tier_up_cache.rs`, warm each engine's own records, and restore the selected index before every two-iteration launch. For cold batch timings retain the index and start with its corresponding native records absent.

### Follow-up validation

The 913 JS regressions, 715 library tests and 29 CLI tests passed. Both encode-checked interpreter corpus runs passed all 1,826 cases. Threshold infinity recorded 26,811,689 interpreted entries and 0 compilations. Threshold 2 recorded 132,642 interpreted entries and 9,775 compilations. The repository branch check passed. Each Zoo comparison used 11 score repetitions. The reference binaries were the integration candidate at `9be0ce70` and the round-three CLI at `23588bb8`.

| Zoo | Instructions vs integration | Score | Wasm size | Instructions vs round three | Score | Wasm size |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| raytrace | -0.75% | -0.49% | +0.26% | -0.75% | +2.71% | +0.23% |
| richards | -0.00% | +0.00% | +0.26% | +0.00% | -0.87% | +0.24% |
| navier-stokes | +0.00% | +0.30% | +0.26% | +0.00% | +0.79% | +0.24% |
| deltablue | +0.09% | -1.08% | +0.26% | +0.09% | -1.12% | +0.23% |
| splay | -0.17% | -1.16% | +0.36% | -0.17% | +1.33% | +0.33% |
| crypto | +0.00% | -0.08% | +0.24% | -0.00% | +1.33% | +0.22% |

Both gates passed every metric.

### Additional short-run application comparisons

The single CLI rerun showed increases on several other promoted applications, particularly VDOM. I retained the zero- and two-iteration index files for each binary, repeated both processes in three interleaved pairs, then replayed both saved histories on each revision. Values are median M instructions per iteration. The first two columns use their respective natural caches. The last two use a shared membership history, synchronized promotion and native records built by the executable under test. Each pair is round three → revised.

| Workload | Default | Synchronized | Round-three history | Revised history |
| --- | ---: | ---: | ---: | ---: |
| app-functional | 700.6 → 737.3 | 359.2 → 361.2 | 762.8 → 762.6 | 762.7 → 762.7 |
| app-mapset | 1,414.1 → 1,397.2 | 913.9 → 915.3 | 913.9 → 915.3 | 1,044.2 → 1,046.0 |
| app-text | 808.0 → 849.8 | 806.7 → 846.2 | 806.7 → 807.7 | 950.4 → 952.5 |
| app-vdom | 632.9 → 621.1 | 598.5 → 599.5 | 697.5 → 698.8 | 1,014.7 → 1,015.1 |

For VDOM, the index left by the initial round-three pair had five groups covering 62 function IDs. The revised pair left four groups covering 55. The difference includes serialization, initialization, mount and run functions. Replaying the four-group history costs an additional 317 M on round three and 316 M on the revision with synchronized promotion. Under the default scheduler the complete five-group replay ranged from 944–2,822 M on round three and 1,000–2,860 M on the revision. Those totals include the guest executing the workload and the concurrent compiler workers. After additional warm launches, the default three-pair medians were 633 M and 621 M. The original single VDOM pair had no poll trace, so its precise guest/worker split is unknown.

## Integration with shared property sites and direct calls

The interpreter retains the integration opcode numbers through `ApplyLiteral`. The three query instructions follow it. The dispatch builder includes every handler from `DescriptorRecipe` through the end of the table. Literal apply lists own their reserved operands. A two-argument `.call` site tries the query only when both live functions have the required intrinsic identities. On a guard failure, it restores any omitted literal key and the ordinary call adapter handles the actual callee and receiver. Bare one- and two-argument scalar calls supply undefined directly and skip collection-method classification. An explicit method receiver retains branded dispatch.

Method resolution consumes the integration reader's 32-byte cell. The native query prefix reads its live holder slot and validates its key and data attributes. The runtime reader fills the same slot on a miss. Literal `in` consumes the same site's compact-shape and watched-prototype absence proof. A dictionary still checks its own mutable entries on every probe. A watch covers up to 63 plain prototypes, guarded by the first prototype identity and mutation epoch. Crossing an exotic resumes HasProperty with the actual string key. The distinct 12-byte own-query cell caches an own slot for a layout and a potentially variable key. It cannot answer an inherited Get or invoke an accessor. The workload module retains both suites.

### Child-realm query matrix

Each cell contains the merged native and interpreted costs above its matched loop control, in instructions per iteration. The last column compares both tiers against `b2c3d806` and gives the largest increase within that row. The four headings for the key distinguish hit or miss and literal or variable.

| Receiver and operation | Hit literal | Hit variable | Miss literal | Miss variable | Max Δ native / interpreted |
| --- | ---: | ---: | ---: | ---: | ---: |
| compact static | 182 / 561 | 201 / 570 | 182 / 495 | 201 / 697 | +0 / -3 |
| compact method | 242 / 520 | 260 / 593 | 242 / 519 | 260 / 591 | +0 / -6 |
| compact call | 514 / 1118 | 533 / 1062 | 512 / 987 | 531 / 1189 | +0 / +1 |
| compact capturedCall | 287 / 762 | 306 / 835 | 285 / 761 | 304 / 833 | +0 / -5 |
| compact in | 117 / 251 | 214 / 232 | 155 / 160 | 300 / 447 | +1 / -4 |
| compact enum | 246 / 542 | 264 / 615 | 243 / 521 | 261 / 593 | +0 / -6 |
| compact descriptor | 418 / 1098 | 370 / 914 | 153 / 905 | 168 / 738 | +0 / -17 |
| compact value | 236 / 2033 | 421 / 2098 | 186 / 1891 | 362 / 2086 | +0 / -6 |
| compact get | 285 / 2095 | 476 / 2160 | 184 / 1891 | 363 / 2086 | +0 / -6 |
| dict static | 230 / 631 | 332 / 638 | 211 / 593 | 292 / 665 | +0 / -3 |
| dict method | 338 / 577 | 438 / 649 | 317 / 623 | 397 / 695 | +0 / -398 |
| dict call | 583 / 1123 | 664 / 1130 | 560 / 1104 | 641 / 1176 | +0 / +1 |
| dict capturedCall | 356 / 767 | 437 / 839 | 333 / 813 | 414 / 885 | +0 / -5 |
| dict in | 127 / 262 | 279 / 361 | 224 / 294 | 339 / 421 | +7 / +2 |
| dict enum | 352 / 600 | 432 / 672 | 319 / 606 | 399 / 678 | +0 / -398 |
| dict descriptor | 624 / 1169 | 690 / 1049 | 394 / 990 | 460 / 693 | +2 / -17 |
| dict value | 415 / 2106 | 431 / 2234 | 379 / 1978 | 395 / 2107 | +0 / -6 |
| dict get | 467 / 2168 | 486 / 2296 | 378 / 1978 | 396 / 2107 | +0 / -6 |
| array static | 464 / 639 | 537 / 717 | 590 / 765 | 663 / 843 | +2 / -3 |
| array method | 1080 / 1230 | 1152 / 1308 | 1206 / 1356 | 1278 / 1434 | -1 / +4 |
| array call | 799 / 1131 | 872 / 1209 | 925 / 1257 | 998 / 1335 | -23 / +1 |
| array capturedCall | 572 / 840 | 645 / 918 | 698 / 966 | 771 / 1044 | -23 / -5 |
| array in | 659 / 729 | 720 / 802 | 1902 / 1972 | 1963 / 2045 | +0 / -5 |
| array enum | 1159 / 1307 | 1231 / 1385 | 1285 / 1433 | 1357 / 1511 | -1 / +4 |
| array descriptor | 695 / 1178 | 768 / 1050 | 585 / 1097 | 657 / 888 | +2 / -17 |
| array value | 534 / 2153 | 567 / 2290 | 602 / 2198 | 635 / 2336 | +0 / -6 |
| array get | 586 / 2216 | 622 / 2352 | 601 / 2198 | 636 / 2336 | +0 / -6 |
| prototype static | 182 / 562 | 201 / 634 | 182 / 560 | 201 / 632 | +0 / -3 |
| prototype method | 242 / 521 | 260 / 593 | 242 / 519 | 260 / 591 | +0 / -6 |
| prototype call | 514 / 1054 | 533 / 1126 | 512 / 1052 | 531 / 1124 | +0 / +1 |
| prototype capturedCall | 287 / 763 | 306 / 835 | 285 / 761 | 304 / 833 | +0 / -5 |
| prototype in | 117 / 187 | 214 / 296 | 155 / 225 | 295 / 377 | +1 / -4 |
| prototype enum | 254 / 547 | 272 / 619 | 243 / 521 | 261 / 593 | +0 / -6 |
| prototype descriptor | 370 / 1238 | 386 / 998 | 153 / 967 | 168 / 668 | +0 / -17 |
| prototype value | 243 / 2046 | 430 / 2175 | 186 / 1954 | 362 / 2084 | +0 / -6 |
| prototype get | 293 / 2108 | 485 / 2237 | 184 / 1954 | 363 / 2084 | +0 / -6 |
| function static | 574 / 816 | 647 / 894 | 714 / 889 | 787 / 967 | +2 / -3 |
| function method | 1456 / 1542 | 1528 / 1620 | 1759 / 1731 | 1831 / 1809 | +3 / +3 |
| function call | 909 / 1308 | 982 / 1386 | 1049 / 1381 | 1122 / 1459 | -23 / +1 |
| function capturedCall | 682 / 1017 | 755 / 1095 | 822 / 1090 | 895 / 1168 | -23 / -5 |
| function in | 730 / 867 | 791 / 940 | 2252 / 2322 | 2313 / 2395 | +0 / -5 |
| function enum | 1466 / 1550 | 1538 / 1628 | 1763 / 1733 | 1835 / 1811 | +3 / +3 |
| function descriptor | 879 / 1340 | 953 / 1152 | 708 / 1317 | 780 / 1011 | +2 / -17 |
| function value | 631 / 2251 | 664 / 2390 | 730 / 2328 | 763 / 2467 | +0 / -6 |
| function get | 683 / 2315 | 719 / 2451 | 729 / 2328 | 764 / 2467 | +0 / -6 |

The complete guard measured 458 promoted and 1,803 interpreted instructions over control, previously 458 and 1,809. Both tiers measured 80 bytes per escaping descriptor.

### Warm inherited reads

Instructions per iteration including the callback, using the original child-realm fixture. The reference columns reproduce the final integration values in `docs/method-cache.md`. The merged fixture prints whole instructions.

| Operation | Native reference | Native merged | Interpreted reference | Interpreted merged |
| --- | ---: | ---: | ---: | ---: |
| control | 244.2 | 244 | 672.4 | 673 |
| plain-call | 317.2 | 316 | 2016.3 | 2017 |
| map-own | 319.2 | 317 | 1649.3 | 1649 |
| map-read | 341.2 | 340 | 1400.3 | 1400 |
| map-call | 466.2 | 464 | 1885.3 | 1885 |
| array-own | 355.2 | 353 | 1407.3 | 1407 |
| array-read | 368.2 | 367 | 1421.3 | 1421 |
| array-call | 1100.2 | 1098 | 2523.3 | 2523 |
| string-length | 379.2 | 378 | 1508.3 | 1508 |
| string-read | 379.2 | 378 | 1432.3 | 1432 |
| string-call | 455.2 | 452 | 2116.3 | 2116 |
| class-own | 313.2 | 311 | 709.4 | 711 |
| class-read | 336.2 | 334 | 765.4 | 769 |
| class-call | 395.2 | 394 | 2114.3 | 2112 |
| subclass-own | 313.2 | 311 | 709.4 | 711 |
| subclass-read | 344.2 | 342 | 773.4 | 777 |
| subclass-call | 403.2 | 402 | 2122.3 | 2120 |
| assigned-own | 313.2 | 311 | 709.4 | 711 |
| assigned-read | 336.2 | 334 | 765.4 | 769 |
| assigned-call | 386.2 | 382 | 2132.3 | 2130 |
| dict-own | 321.2 | 319 | 1376.3 | 1376 |
| dict-read | 333.2 | 331 | 1397.3 | 1397 |
| dict-call | 383.2 | 379 | 2183.3 | 2182 |

### Warm applications

Millions of page-thread instructions per operation. Each workload uses six batches in a child realm and the median of the final five. Threshold 2 allows background promotion. An infinite threshold keeps the entire workload interpreted. Both revisions ran the same source and driver.

| Application | Threshold 2 before | Merged | Δ | Interpreter before | Merged | Δ |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| app-async | 186.06 | 185.95 | -0.06% | 276.06 | 278.67 | +0.95% |
| app-classes | 237.83 | 235.35 | -1.04% | 492.56 | 497.30 | +0.96% |
| app-eventloop | 329.85 | 284.25 | -13.83% | 786.67 | 743.75 | -5.46% |
| app-functional | 289.71 | 290.68 | +0.34% | 872.87 | 876.16 | +0.38% |
| app-generators | 1235.11 | 1235.06 | -0.00% | 1285.80 | 1289.46 | +0.28% |
| app-json | 960.58 | 961.33 | +0.08% | 1285.03 | 1283.70 | -0.10% |
| app-mapset | 464.67 | 455.34 | -2.01% | 1210.54 | 1167.45 | -3.56% |
| app-number | 683.48 | 681.22 | -0.33% | 2001.97 | 2029.68 | +1.38% |
| app-objects | 342.53 | 345.84 | +0.97% | 684.21 | 693.58 | +1.37% |
| app-proxy | 583.06 | 562.39 | -3.54% | 1106.01 | 1087.50 | -1.67% |
| app-templating | 305.47 | 305.47 | +0.00% | 439.58 | 441.27 | +0.38% |
| app-text | 644.41 | 644.36 | -0.01% | 1271.54 | 1270.55 | -0.08% |
| app-typedarray | 1091.16 | 1090.62 | -0.05% | 2908.44 | 2942.28 | +1.16% |
| app-vdom | 635.69 | 637.55 | +0.29% | 2007.67 | 2019.22 | +0.57% |

The same child-realm application fixture also ran against the test executable used for the integration landing at `007d62a1`. Percentages below compare the merged engine with that second parent.

| Workload | Promoted change | Interpreted change |
| --- | ---: | ---: |
| app-async | -0.00% | +0.10% |
| app-classes | -0.13% | -0.84% |
| app-eventloop | -0.17% | +0.43% |
| app-functional | +0.01% | +0.18% |
| app-generators | +0.00% | +0.13% |
| app-json | -0.01% | -1.01% |
| app-mapset | -0.00% | +0.19% |
| app-number | +0.00% | +0.17% |
| app-objects | -1.67% | -0.44% |
| app-proxy | -0.89% | -1.77% |
| app-templating | +0.16% | -0.20% |
| app-text | -0.03% | +0.18% |
| app-typedarray | +0.00% | +0.43% |
| app-vdom | +0.12% | +0.14% |

The 918 JS regressions, 719 library tests, 29 CLI tests, both 1,836-case interpreter corpora and the agent check passed. All six Zoo execution scores and instruction counts passed. The full gate reported one failure on DeltaBlue compile CPU time, 0.486 to 0.578 seconds (+18.9%), with +0.4% compile instructions. Nine additional alternating pairs using the gate's compiler measured 0.450 to 0.438 seconds by its minimum-time rule (−2.8%), and −0.6% by median. The repeated measurement used the same binaries, source, cores and budgets.

## Integration with enumerated keys and frame-register locals

A compact enumeration snapshot can give a string its canonical name and original slot. A query validates that slot against the current receiver's size and immutable layout key. This works on a second receiver with the same slot and name, even if its layout or attributes differ. The propertyIsEnumerable answer uses the current receiver's attributes. A different slot uses the canonical integer with the ordinary lookup. A dictionary uses its own index, including its existing text-alias recovery where needed. The compact hit performs no hash, text comparison or cache write. It adds no storage per key, object, site or Store.

The 32-byte property site still holds method lookup and watched prototype-chain absence. Both typeof and literal in distinguish a true absence (mode 512–1023) from an own or inherited property whose data value is undefined. The separate 12-byte variable-key own-slot site remains available for unhinted strings. A borrowed interpreter lexical register receives its TDZ check in argument order. Later arguments must be unable to change the register. The six enumeration and keyed-access instructions retain their numbers. The query instructions follow at 249–251.

The Browser fixture enumerates all four fields of an input record and tests each with a captured hasOwnProperty using has.call(o, k). The matched control enumerates the same fields and increments the same counter. Before connecting the hint, this cost **632 / 778** extra instructions per key. The integrated code costs **240 / 526**. Across eight own queries the React factory's full-minus-no-own difference fell from the published **5,030 / 7,054** to **2,179 / 4,440** instructions per element.

Instructions per iteration over the matched control. Each cell gives promoted / tier 0.

| Receiver and operation | Hit literal | Hit variable | Miss literal | Miss variable |
| --- | ---: | ---: | ---: | ---: |
| compact static | 187 / 568 | 206 / 580 | 187 / 502 | 206 / 707 |
| compact capturedCall | 297 / 768 | 318 / 844 | 294 / 767 | 315 / 842 |
| compact descriptor | 426 / 1136 | 381 / 956 | 158 / 943 | 176 / 780 |
| compact value | 236 / 945 | 428 / 1000 | 186 / 739 | 369 / 923 |
| compact get | 285 / 942 | 483 / 998 | 184 / 804 | 370 / 988 |
| dict static | 229 / 638 | 365 / 583 | 210 / 600 | 325 / 675 |
| dict capturedCall | 360 / 773 | 475 / 783 | 337 / 819 | 452 / 894 |
| dict descriptor | 636 / 1207 | 706 / 1025 | 404 / 1028 | 473 / 735 |
| dict value | 418 / 1017 | 438 / 1006 | 382 / 824 | 402 / 943 |
| dict get | 470 / 1014 | 493 / 1068 | 381 / 824 | 403 / 943 |
| array static | 468 / 643 | 541 / 721 | 594 / 769 | 667 / 847 |
| array capturedCall | 576 / 843 | 649 / 921 | 702 / 969 | 775 / 1047 |
| array descriptor | 701 / 1181 | 774 / 1053 | 591 / 1100 | 663 / 891 |
| array value | 533 / 995 | 566 / 1118 | 601 / 1040 | 634 / 1163 |
| array get | 585 / 1057 | 621 / 1180 | 600 / 1040 | 635 / 1163 |
| prototype static | 187 / 569 | 206 / 644 | 187 / 567 | 206 / 642 |
| prototype capturedCall | 297 / 769 | 318 / 844 | 294 / 767 | 315 / 842 |
| prototype descriptor | 378 / 1277 | 397 / 1040 | 158 / 1005 | 176 / 710 |
| prototype value | 243 / 890 | 437 / 1009 | 186 / 799 | 369 / 918 |
| prototype get | 293 / 952 | 492 / 1071 | 184 / 799 | 370 / 918 |
| function static | 580 / 822 | 653 / 900 | 720 / 895 | 793 / 973 |
| function capturedCall | 688 / 1022 | 761 / 1100 | 828 / 1095 | 901 / 1173 |
| function descriptor | 887 / 1343 | 961 / 1155 | 716 / 1320 | 788 / 1014 |
| function value | 630 / 1159 | 663 / 1282 | 729 / 1168 | 762 / 1291 |
| function get | 682 / 1221 | 718 / 1344 | 728 / 1168 | 763 / 1291 |

The embedder guard measured 458 / 1411 over control. Fresh data and accessor descriptors both occupied 80 bytes.

| JSX workload | Over control |
| --- | ---: |
| factory-10 | 7298 / 19609 |
| redux-10 | 7250 / 18765 |
| factory-no-own | 5119 / 15169 |
| redux-no-own | 5056 / 14497 |
| update-5 | 1666 / 4767 |
| changed-5 | 2944 / 7865 |

Four-key enumeration including the driver, control 1179 / 5839, captured call 2137 / 7943. Per key over control 240 / 526.

## Linked Browser realms at d7e54c62

A runtime-image prelude installed the same membership function in a root and two child realms. The root queried a present field of its record, the child queried a different, absent field, and the root repeated its first query using the same string object. At d7e54c62 the repeated query returned false for all three realm orders, with both computed strings and literal strings supplied by a dynamic function. The e3c04d30 control returned true. The receiver can be an ordinary null-prototype record. Global membership for the installer-deleted names agreed across revisions.

A wrapper probe exercised both directions. On a false negative, `key in record ? record[key] : null` returned null and the next field read threw `Cannot read property of null or undefined`. On a false positive, an optional-handler check passed and calling the missing method threw `Can't call a non-function object`. Both operations produced their expected values on e3c04d30 and on the fixed Browser runtime. The embedder's private DOM suites and Speedometer were outside this run.

The canonical-name cache saved three string references in realm banks while leaving their two numeric name offsets in the Store. Returning from the child restored a reference that now identified the wrong offset. All five values now have Store lifetime. The cache retains at most two static string headers and one flat string of up to 64 code units backed by at most 64 elements. It adds no storage or instructions to a lookup. The padded Browser realm bank loses three 16-byte fields.

Two call paths had independent failures.

- A two-argument typed installer call followed by a read of the result's `value` qualified for descriptor projection. Projection tried to load the import name as a JavaScript function and threw `ReferenceError`. The compiler now checks the installer's binding resolver for both calls in a projected guard. A match uses the existing typed lowering, including argument checks and host exceptions.
- A strict function can call itself through a member with the name of a query intrinsic. Its native self-tail branch skipped the fallback that reconstructs an elided literal. The callee received `undefined`. The self-transfer now evaluates the literal in that branch. Ordinary query hits still pass the name offset.

The Browser regression runs precompiled page and typed installers, lazy classic units with a 10,000-call threshold, and eval and Function code. It checks active-realm global deletion and later declarations, borrowed intrinsics, changing Proxy answers, host re-entry, host exceptions and calls on either side of tier-up. To reproduce the native self-transfer, run `FERROSCRIPT_TIER_THRESHOLD=0 target/test262/ferroscript run --tiered tests/js/own-query-tail-operand.js`. Its first line changed from Node's `true/entry/2` to `true//2` at d7e54c62 and matches Node again with the fix. Separately, a deletion issued against a foreign global left its property visible in both revisions. Performing the deletion in the owning realm removed it in both.

### Query matrix cost

Median page-thread user instructions per iteration including the callback and loop, using the 8,192-iteration child-realm fixture above. The full guard held at 1,019.2 promoted and 2,911.3 interpreted. Subtracting its control gives 458.0 and 1,411.0 on both builds. Both descriptor kinds still occupy 80 bytes. The following are all cells whose measurements differed at the precision printed by the fixture. The other cells matched exactly.

| Tier | Receiver / result / key / operation | d7e54c62 | Fixed |
| --- | --- | ---: | ---: |
| Promoted | function / hit / constant / descriptor | 1423.8 | 1423.7 |
| Interpreted | compact / hit / constant / descriptor | 2855.2 | 2854.7 |
| Interpreted | compact / miss / variable / get | 2706.6 | 2706.5 |
| Interpreted | dict / hit / constant / static | 2356.6 | 2356.5 |
| Interpreted | dict / hit / variable / descriptor | 2808.9 | 2808.4 |
| Interpreted | dict / miss / constant / descriptor | 2747.0 | 2747.3 |
| Interpreted | array / hit / constant / descriptor | 2900.1 | 2899.0 |
| Interpreted | array / hit / variable / descriptor | 2772.2 | 2771.6 |
| Interpreted | prototype / hit / constant / descriptor | 2995.9 | 2995.1 |
| Interpreted | prototype / miss / constant / descriptor | 2723.4 | 2723.2 |
| Interpreted | function / hit / constant / static | 2540.9 | 2540.3 |
| Interpreted | function / hit / constant / method | 3232.3 | 3232.8 |
| Interpreted | function / hit / constant / call | 3029.9 | 3029.4 |
| Interpreted | function / hit / constant / capturedCall | 2740.4 | 2740.9 |
| Interpreted | function / hit / constant / in | 2586.9 | 2586.3 |
| Interpreted | function / hit / constant / enum | 3240.4 | 3240.9 |
| Interpreted | function / hit / variable / method | 3311.0 | 3310.9 |
| Interpreted | function / hit / variable / value | 3001.2 | 3000.6 |
| Interpreted | function / hit / variable / get | 3062.6 | 3063.2 |
| Interpreted | function / miss / constant / descriptor | 3038.6 | 3038.8 |
