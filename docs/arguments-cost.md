# The cost of JavaScript arguments on a linked page

Copying two arguments with `Array.prototype.slice.call(arguments)` fell from **16,132 to 935 instructions in native code** and from **18,465 to 2,543 in tier 0**, including the loop and call. The original implementation ran the generic JavaScript slice loop on a receiver with two known, present elements. Its first property-presence query could build the entire arguments descriptor map. Both tiers now copy those elements directly after validating the actual methods. A getter, a replacement method or a receiver with altered descriptors still takes the corresponding JavaScript path.

## Measurement

The baseline is integration commit `d8391dba`. The experiment creates a Browser runtime, enters a child document realm, links the definitions as one classic script, then links the warmup and driver separately. The loop calls the function each time and stores the result in a page global. Tier 0 sets the threshold to infinity. Native compiles both the caller and the callee. The runtime built-ins are compiled in both configurations. The native rows have zero tier-0 entries. The timed interval excludes compilation, linking, realm creation and 40 warmup iterations.

The table reports the minimum user-mode instructions of three runs divided by 8,192, rounded to the nearest instruction. Measurements used one pinned hardware thread on a Ryzen 9 7950X. The embedder measured 24,078 and 24,616 for the original idiom on `95b48a8d`, with a 2,084-instruction control. Its default configuration promotes the caller. Our native configuration compiles every function, and the baseline includes subsequent engine changes. The absolute control costs below give the denominator for comparisons on this engine.

`bench/arguments-cost.py DIR` generates the sources, warmups and drivers, including the identity-guarded fallback from the page. Build the existing probe with `scripts/agent-cargo.sh build --example interp_props` and run `target/test262/examples/interp_props child inf DIR` or replace `inf` with `native`. An optional final argument selects a single row. The example prints instructions, nanoseconds and tier-0 entries after the repetition number.

| Incoming | Tier | Mode | Constant control | Original slice | Guarded literal |
| --- | --- | --- | --- | --- | --- |
| 0 | native | sloppy | 169 → 169 | 7,199 → 875 | 6,340 → 5,797 |
| 0 | native | strict | 169 → 169 | 7,234 → 869 | 6,166 → 5,793 |
| 0 | tier 0 | sloppy | 1,662 → 1,665 | 9,470 → 2,239 | 10,274 → 9,075 |
| 0 | tier 0 | strict | 1,658 → 1,661 | 9,416 → 2,235 | 10,032 → 9,074 |
| 2 | native | sloppy | 207 → 207 | 16,132 → 935 | 2,129 → 1,453 |
| 2 | native | strict | 207 → 207 | 16,168 → 929 | 2,384 → 1,446 |
| 2 | tier 0 | sloppy | 1,866 → 1,869 | 18,465 → 2,543 | 6,689 → 4,831 |
| 2 | tier 0 | strict | 1,862 → 1,865 | 18,413 → 2,539 | 6,447 → 4,827 |
| 8 | native | sloppy | 374 → 374 | 38,192 → 1,117 | 2,187 → 1,391 |
| 8 | native | strict | 374 → 374 | 38,228 → 1,111 | 2,442 → 1,384 |
| 8 | tier 0 | sloppy | 2,594 → 2,597 | 41,388 → 3,326 | 7,538 → 5,625 |
| 8 | tier 0 | strict | 2,590 → 2,593 | 41,336 → 3,322 | 7,295 → 5,621 |

The zero-argument guarded literal still reads indices 0 and 1 and returns an array of length two. At eight arguments it still reads only the first two. The original slice copies all eight. The wide-call regression compares the actual values at positions four through eight as well as the length.

## What one iteration executes

The following counts come from single-stepping the generated machine code from entry to return of the linked driver. Subtracting a warmed one-iteration trace from a two-iteration trace removes entry and exit costs. No collection occurred in these short traces. The worktree-local `target/arguments-cost/` holds the paired per-phase JSON traces, helper counts, generated inputs and raw PMU samples. Long-loop PMU counts include amortized allocation and collection. They are the numbers used for the targets.

Each instruction is assigned once. Once execution reaches a named operation, its callees and tail calls stay in that phase until it returns. Descriptor expansion and the intrinsic guard have separate buckets. Dispatch instructions before entry to a named helper remain with its caller. The result-allocation row includes checking whether the receiver is an Array. The final result-length write can share a define helper with element writes.

| Phase | Original native | Original tier 0 | Guarded native | Guarded tier 0 |
| --- | --- | --- | --- | --- |
| Caller, dispatch, scope and sink | 634 → 441 | 2,977 → 1,937 | 923 → 984 | 4,861 → 4,286 |
| New arguments receiver and element snapshot | 110 → 0 | 110 → 0 | 110 → 0 | 110 → 0 |
| Mapping setup | 0 → 0 | 82 → 0 | 0 → 0 | 226 → 0 |
| Outer property Gets | 951 → 0 | 862 → 0 | 912 → 469 | 862 → 419 |
| Call intrinsic | 116 → 0 | 116 → 0 | 0 → 0 | 0 → 0 |
| Slice entry, JS shim, conversions and calls between phases | 4,798 → 0 | 4,798 → 0 | 0 → 0 | 0 → 0 |
| LengthOfArrayLike | 311 → 0 | 311 → 0 | 0 → 0 | 0 → 0 |
| Start and end | 334 → 0 | 334 → 0 | 0 → 0 | 0 → 0 |
| Result choice and allocation | 1,028 → 0 | 1,028 → 0 | 0 → 0 | 0 → 0 |
| HasProperty | 2,100 → 0 | 2,100 → 0 | 0 → 0 | 0 → 0 |
| Expand arguments descriptors | 2,155 → 0 | 2,155 → 0 | 0 → 0 | 0 → 0 |
| Indexed Get | 2,552 → 0 | 2,552 → 0 | 184 → 0 | 438 → 0 |
| Define result elements / final length | 909 → 0 | 909 → 0 | 0 → 0 | 126 → 126 |
| Guard current methods and realm | 0 → 381 | 0 → 381 | 0 → 0 | 0 → 0 |
| Copy or construct the result on a hit | 0 → 113 | 0 → 225 | 0 → 0 | 0 → 0 |
| Total | 15,998 → 935 | 18,334 → 2,543 | 2,129 → 1,453 | 6,623 → 4,831 |

The baseline native two-argument trace contains 1,218 instructions directly in scalar explicit dispatch, 946 in property-chain walking, 703 in property-map insertion, 652 in own-property lookup and 507 in the descriptor-expansion function itself. NumberToString accounted for 212, static string lookup for 220 and string hashing for 84. These exclusive symbol counts are included in the phase totals. The two generic indexed Gets do more than read two GC slots. The shim performs a presence check, obtains the property, checks descriptor flags and inserts the value into a fresh result, converting numeric keys and consulting the prototype chain where necessary. The generic operation uses the intrinsic Array for a non-array receiver. An installed Array species getter never participates in that case. The fast path consults neither the receiver’s constructor nor its iterator for slice.

The columns below give native / tier-0 instructions for the baseline at each arity. The last group includes native helper dispatch in the JS shim, interpreter operand dispatch and the driver's assignment.

| Args | Body | Mode | Wrapper and mapping | Outer Gets and call | Length, bounds and result | Index steps and descriptors | Driver, JS loop and other | Total |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | slice | sloppy | 69 / 152 | 1,067 / 978 | 1,535 / 1,535 | 449 / 449 | 4,079 / 6,290 | 7,199 / 9,404 |
| 0 | slice | strict | 71 / 71 | 1,067 / 978 | 1,535 / 1,535 | 449 / 449 | 4,112 / 6,317 | 7,234 / 9,350 |
| 0 | guarded | sloppy | 69 / 296 | 912 / 862 | 0 / 0 | 4,443 / 4,393 | 850 / 4,656 | 6,274 / 10,207 |
| 0 | guarded | strict | 71 / 71 | 912 / 862 | 0 / 0 | 4,268 / 4,394 | 849 / 4,638 | 6,100 / 9,965 |
| 2 | slice | sloppy | 110 / 192 | 1,067 / 978 | 1,673 / 1,673 | 7,716 / 7,716 | 5,432 / 7,775 | 15,998 / 18,334 |
| 2 | slice | strict | 112 / 112 | 1,067 / 978 | 1,673 / 1,673 | 7,717 / 7,717 | 5,465 / 7,802 | 16,034 / 18,282 |
| 2 | guarded | sloppy | 110 / 336 | 912 / 862 | 0 / 0 | 184 / 564 | 923 / 4,861 | 2,129 / 6,623 |
| 2 | guarded | strict | 112 / 112 | 912 / 862 | 0 / 0 | 438 / 564 | 922 / 4,843 | 2,384 / 6,381 |
| 8 | slice | sloppy | 230 / 312 | 1,067 / 978 | 1,697 / 1,697 | 25,787 / 25,787 | 9,210 / 12,343 | 37,991 / 41,117 |
| 8 | slice | strict | 232 / 232 | 1,067 / 978 | 1,697 / 1,697 | 25,788 / 25,788 | 9,243 / 12,370 | 38,027 / 41,065 |
| 8 | guarded | sloppy | 235 / 456 | 912 / 862 | 0 / 0 | 184 / 564 | 861 / 5,589 | 2,192 / 7,471 |
| 8 | guarded | strict | 237 / 232 | 912 / 862 | 0 / 0 | 438 / 564 | 860 / 5,571 | 2,447 / 7,229 |

### Creation and reads

* Both tiers already had a compact arguments wrapper. Its nonempty private GC array snapshots the incoming references. The zero-argument case shares the empty buffer. Up to four references can initialize a fixed array directly. Wider snapshots use an array copy. The wrapper starts with its creation realm's Object prototype, a lazy property map, a nullable mapping and the correct callee or poison function. No per-index descriptor is necessary at this point.
* Native lowering declares the implicit binding before the body if it can be referenced. Binding and environment passes can keep a private binding in a Wasm local. The general entry receives parent Scope, this, a GC JSArgs vector and call metadata. The small-call entry receives four reference slots and the actual count. A materialized arguments object still needs an independent snapshot because a caller can reuse a call buffer. An ordinary early scalar entry cannot discard values above its supported width if the callee can forward or expose them. In the baseline two-argument native index row, 110 instructions were in wrapper creation, 99 in the vector fallback and 92 in numeric indexing.
* In tier 0 the general arguments prologue requests a Scope, declares the binding, initializes any parameter aliases and releases its bookkeeping on return. Scoped parameters take scope slots. Sloppy simple parameters can alias eligible indices. Strict functions, non-simple parameter lists and zero-formal functions have no index aliases. On this baseline the zero-formal interpreted slice still spent 82 instructions entering mapping setup, which returned without a live alias. In the guarded two-argument trace, tier 0 alone spent 2,112 instructions in the dispatch loop, 452 in cached name reads, 448 in variable-map reads and 347 in variable-map writes.
* A compact arguments integer read already had a numeric route through the element array and optional mapped scope slot. A named length read used the object-property machinery. A missing index can run an inherited getter with the arguments object as `this`. Descriptor operations can expand indices, writable/deletable length, callee and the iterator into the ordinary property map. The general path preserves deletions, index order and overridden descriptors.
* The guarded literal evaluates both dynamic property Gets and both identity comparisons before reading indices. In the baseline native two-argument trace, the two numeric reads cost 184 exclusive instructions in the index helper and the comparisons cost 152 in strict equality. The rest includes the wrapper, the caller and the fresh result. A failed check executes the original fallback with the actual arguments receiver.

## Changes in the two tiers

**Virtual reads.** Both emitters recognize a leaf that returns the count or a fixed actual. The native scalar entry reads its count or scalar argument slots. Tier 0 can return an in-range value or count from the caller's register window at its ordinary guarded small-call boundary. A missing index constructs the real receiver before performing the lookup. The slow edge can invoke user code.

A broader, conservative source proof keeps a passive binding in the activation. A valid small-integer read can use the incoming JSArgs and length directly. Passing the binding on, using a non-integer key or handling a missing index creates one private wrapper and saves it. Later reads consult that same object. A getter can save the receiver, alter an index or delete its length and the rest of the activation sees those changes. The proof rejects rebinding, shadowing, dynamic scope, captures and unsupported syntax. The general Scope path handles direct eval and `with`. For a sloppy named formal the broader proof also rejects references to that formal, including writes and redeclarations. A literal property-return leaf has no observer of a separate formal binding. Actual aliases, duplicate bindings that need mapping, and nested observers keep the general rules. See [mapped arguments](mapped-arguments.md).

**Slice.** A null property map proves the original length and index descriptors are intact. Direct cell writes can change their values, which consumers read live. For primitive numeric bounds or omitted bounds, slice copies the range directly. A live mapping reads each current mapped parameter slot. Coercible objects, changed length, deleted indices and accessors go through the generic algorithm, in its original order. The result belongs to the active slice intrinsic's realm.

For a zero-formal function returning the idiom, the compiler can supply its incoming actuals directly. For the two common lookup chains it checks the evaluated Array value or fresh array literal, the current slice data descriptor, its function's own properties and actual prototype, the current call data descriptor, code identities, realm tags and remaining call depth. The intrinsic Array constructor's own `prototype` property is non-writable and non-configurable. Two integer hints locate dictionary entries and each use checks the current key, flags and value. Compact maps use their live shape slots. The hints retain no object or realm. On a miss, all observable Gets run in source order. A getter on a fresh literal sees that literal. Other `obj.slice.call` expressions evaluate the two Gets normally before the adapter guard. Overridden methods receive the real arguments object and the original arity. Two small scalar arguments can initialize the same packed result representation used for a literal.

**Iteration and apply.** Array.from with the default constructor and no mapper, and array spread, can copy live compact elements while the creation realm's iterator and next-method guards hold. A replaced iterator, modified arguments descriptor or custom constructor takes the ordinary path. These checks differ from slice and apply, which read an array-like list and ignore its iterator. For Function.prototype.apply, small actuals can enter the target as scalar references. Wider calls and suspended or observable consumers receive independent snapshots. A user callback may mutate the source while the target is using its input list. The optimized adapter holds its logical depth level across the call and restores it on return and exception. Concat uses that apply path while retaining its own spreadability and species semantics.

Native already recognized some passive apply forwarders on the baseline. Here tier 0 recognizes them as well, and native callers with scalar inputs can forward without reconstructing the array. A variadic native forwarder keeps its original **wide vector entry** in addition to the scalar entry. RayTrace uses the Prototype library's `this.initialize.apply(this, arguments)` in constructors. Replacing the wide entry with a four-value adapter gave a wrong scene checksum even though the arity survived. The regression now checks an eight-argument constructor, slice and forwarder.

The separate `agent/brand-calls` work lowers literal-array call adapters and bound functions. Both approaches can use the scalar explicit-this frontend. This change handles the implicit binding in its owning activation and uses the same current-realm Function.prototype slot validation from that branch. A key or accessor change is checked at the actual holder. No literal-array adapter or bound-function lowering is required for these measurements.

## Operation matrix and remaining costs

| Two incoming arguments | Native sloppy | Native strict | Tier 0 sloppy | Tier 0 strict |
| --- | --- | --- | --- | --- |
| Constant return | 207 → 207 | 207 → 207 | 1,866 → 1,869 | 1,862 → 1,865 |
| Named parameter b | 214 → 214 | 214 → 214 | 1,331 → 1,333 | 1,322 → 1,324 |
| arguments.length | 975 → 211 | 971 → 211 | 2,958 → 1,313 | 2,860 → 1,313 |
| arguments[1] | 702 → 395 | 698 → 389 | 2,955 → 1,293 | 2,857 → 1,293 |
| arguments[one] | 877 → 577 | 873 → 571 | 3,014 → 2,051 | 2,916 → 2,047 |
| arguments.length with two formals | 1,525 → 211 | 1,031 → 211 | 4,265 → 1,313 | 3,574 → 1,313 |
| arguments[1] with two unused formals | 1,354 → 395 | 758 → 389 | 4,359 → 1,293 | 3,571 → 1,293 |
| arguments[a] with numeric formal a | 1,477 → 1,477 | 885 → 567 | 4,272 → 4,278 | 3,549 → 2,004 |
| Named b with the same numeric inputs | 208 → 208 | 208 → 208 | 1,319 → 1,321 | 1,310 → 1,312 |
| arguments[one] with two unused formals | 1,540 → 629 | 935 → 623 | 4,418 → 2,098 | 3,630 → 2,094 |
| Set b, read arguments[1] | 1,364 → 1,364 | 758 → 569 | 4,462 → 4,466 | 3,674 → 2,116 |
| [a,b] | 298 → 298 | 298 → 298 | 2,391 → 2,397 | 2,387 → 2,393 |
| Read slice and call, return [a,b] | 1,272 → 829 | 1,411 → 968 | 5,108 → 4,667 | 5,104 → 4,663 |
| Guarded literal and replaced-method arm | 2,129 → 1,453 | 2,384 → 1,446 | 6,689 → 4,831 | 6,447 → 4,827 |
| for-loop copy | 2,946 → 1,644 | 2,939 → 1,638 | 7,990 → 4,168 | 7,748 → 4,164 |
| Array.prototype.slice.call(arguments) | 16,132 → 935 | 16,168 → 929 | 18,465 → 2,543 | 18,413 → 2,539 |
| Array.prototype.slice.call(arguments,1) | 12,786 → 934 | 12,828 → 928 | 15,202 → 2,528 | 15,150 → 2,524 |
| [].slice.call(arguments,1) | 12,818 → 860 | 12,858 → 854 | 15,265 → 2,424 | 15,213 → 2,420 |
| Array.from(arguments) | 13,403 → 1,612 | 13,503 → 1,707 | 15,768 → 3,375 | 15,773 → 3,474 |
| [...arguments] | 9,147 → 1,142 | 9,141 → 1,138 | 11,270 → 2,731 | 11,173 → 2,729 |
| target.call(this,a,b) | 1,205 → 757 | 1,390 → 942 | 4,058 → 3,621 | 4,058 → 3,620 |
| target.apply(this,arguments) | 1,697 → 809 | 1,652 → 803 | 8,170 → 3,364 | 8,079 → 3,319 |
| target.apply(null,arguments) | 1,667 → 808 | 1,661 → 802 | 8,152 → 3,330 | 8,100 → 3,326 |
| Array.prototype.concat.apply([],arguments) | 6,670 → 2,337 | 6,706 → 2,331 | 9,188 → 4,245 | 9,136 → 4,241 |
| Pass to read(v), return v[1] | 769 → 773 | 971 → 979 | 3,793 → 3,264 | 3,740 → 3,306 |
| Return the object | 598 → 598 | 593 → 594 | 2,580 → 2,041 | 2,482 → 2,039 |

The two-argument sloppy function gives the following comparisons.

| Target | Measured comparison |
| --- | --- |
| Length within 30 of a named parameter | 211 versus 214, a difference of −3. |
| In-range fixed index within 30 of a named parameter | 395 versus 214, a difference of +181. The leaf body takes 23 instructions. Its missing-index edge can expose the callee to a prototype getter, so an arbitrary call still enters through the full context protocol. The trace contains 146 instructions in explicit dispatch and 64 in its scalar frontend. The named-parameter caller instead has a 28-instruction direct-target guard. A direct entry guarded by both target and minimum arity could omit the cold edge for this call. |
| Slice within 400 of loop-and-call control | 935 versus 207, a difference of +728. The final native trace charges 381 to the live method checks, 146 to explicit dispatch and 113 to the scalar result helper. Reaching 400 would require removing at least another 329 instructions, for example with an invalidatable proof across the complete lookup chain and a direct entry that knows its callee on a miss. A cached method value alone would lose observable overwrites. |
| Slice within 150 of a named literal plus the method lookups | 935 versus 829, a difference of +106. |
| Apply within 60 of explicit call | 809 versus 757, a difference of +52. Both perform the dynamic lookup and preserve the target's receiver. |

In tier 0, the fixed index and length cost 1,293 and 1,313 against 1,333 for the named parameter. The loop-and-call control is 1,869 and slice costs 2,543, a difference of 674. The tier-0 copy loop still executes its own JS loop, growable array stores and interpreter dispatch. An arbitrary computed key also evaluates its expression, checks the integer and preserves the real receiver if property conversion or a missing index can invoke user code. With a numeric formal as the key, `function read(a,b){return arguments[a]}` measures 1,477 natively and 4,278 interpreted in sloppy mode. The matched named-parameter controls are 208 and 1,321. In strict mode the read measures 567 and 2,004 against 208 and 1,312. The sloppy proof conservatively declines a referenced mapped formal. Improving this case would require proving that neither the key expression nor the rest of the activation can observe an alias update, and lowering the computed key against the input window on the direct entry. Passing the whole object to an unknown consumer saves interpreter scope setup. In native code it still costs roughly the same as the baseline because the consumer can retain the object.

## Memory

Build the fixtures with `bench/arguments-cost.py DIR --heap` and run the probe with `FERROSCRIPT_PROP_HEAP=1 FERROSCRIPT_PROP_SAMPLES=1`. The driver fills 1,024 existing result slots with distinct escaped objects. After warmup it clears the slots and collects. A second collection after filling measures live bytes. Each number below subtracts a matching function storing null and divides by 1,024. Fixed runtime code, peak allocation traffic and process RSS are outside this live-object measurement.

| Formals and body | Tier | 0 actuals | 2 actuals | 8 actuals |
| --- | --- | --- | --- | --- |
| No formals, sloppy | native | 40 → 40 | 64 → 64 | 88 → 88 |
| No formals, sloppy | tier 0 | 40 → 40 | 64 → 64 | 88 → 88 |
| No formals, strict | native | 40 → 40 | 64 → 64 | 88 → 88 |
| No formals, strict | tier 0 | 40 → 40 | 64 → 64 | 88 → 88 |
| Unused a and b, sloppy | native | 40 → 40 | 184 → 64 | 208 → 88 |
| Unused a and b, sloppy | tier 0 | 40 → 40 | 192 → 64 | 216 → 88 |
| Unused a and b, strict | native | 40 → 40 | 64 → 64 | 88 → 88 |
| Unused a and b, strict | tier 0 | 40 → 40 | 64 → 64 | 88 → 88 |
| Assign a, sloppy | native | 40 → 40 | 184 → 184 | 208 → 208 |
| Assign a, sloppy | tier 0 | 40 → 40 | 192 → 192 | 216 → 216 |
| Assign a, strict | native | 40 → 40 | 64 → 64 | 88 → 88 |
| Assign a, strict | tier 0 | 40 → 40 | 64 → 64 | 88 → 88 |

A passive count or in-range read that never exposes a receiver allocates **zero bytes for an arguments object**. The general materialized representation still uses a 40-byte wrapper with a shared empty buffer or an independent dense reference buffer. A genuinely observable sloppy mapping adds its slots, mapping record and retained parameter environment. Assigning through either side remains linked until the index disconnects. No record, heap cell or prologue is added to a function with no implicit use. The two-argument no-use control measured 207 → 207 instructions natively and 1,866 → 1,869 in tier 0, including the changed shared dispatch. The named-parameter probe recorded zero calls to wrapper creation, mapping, descriptor materialization and forwarding in both tiers. Direct eval can introduce an implicit use at runtime. The new tier-0 instructions occupy bytecode operands. The interpreter record remains 36 bytes per function. A broader lazy binding reserves one register per active eligible tier-0 frame, or a nullable Wasm local in native code. There are two non-owning i32 dictionary hints per runtime instance (8 bytes of payload, 32 bytes of VM global storage for two separately defined 16-byte globals). The linked Browser runtime grew from 2,155,502 to 2,161,015 Wasm bytes (+0.26%). Its serialized native image grew from 14,944,672 to 14,989,328 bytes, including an ELF text section of 10,207,232 → 10,240,000 bytes (+0.32%). Those costs are shared across script units.

## Application workloads

The 33 independent child-realm fixtures are the same one-invocation cost-study applications, parsers, libraries and Zoo drivers as the [page-property study](interp-props.md). Linking and initializing the fixture source precede the driver. Code that the workload itself generates and compiles inside the timed invocation is included, notably CodeLoad evaluating jQuery. Each fixture's existing digest check executes during measurement. Dynamic eval and Function units use the same tier policy as the outer script (`FERROSCRIPT_EVAL_TIER0=0` and threshold 0 for native, enabled and threshold infinity for tier 0). Without that setting the eager Handlebars, jQuery and Uglify fixtures would still enter the interpreter for generated code. Each reported time and instruction count is a median of three fresh Stores pinned to one CPU. Baseline and candidate order alternates between samples. Times include collections during the driver. A single fixture's elapsed-time change can reflect scheduling and collector timing.

For the source census, `node bench/arguments-census.cjs FIXTURE_DIR COUNTED_DIR` generates a separate counted fixture directory. Run it through the same probe with `FERROSCRIPT_PROP_SAMPLES=1 FERROSCRIPT_PROP_STDOUT=1`. The generator parsed each fixture with Acorn and incremented a counter on evaluated `arguments` identifier expressions inside ordinary-function scope. The counter resets immediately before the driver. Property names, labels and bindings are excluded. Native and tier 0 produced the same read counts. The CodeLoad fixture evaluates the jQuery 1.7.2 source indirectly. Its 53 identifier sites are instrumented inside that evaluated payload. Parser inputs remain data. These sites and counts describe the fixture source. They exclude the precompiled JS built-ins. The separate runtime census counts helper invocations during the same driver. An invocation of the descriptor helper can find a previously materialized map. The baseline helper census used the default eval policy, including interpreted generated code in those three eager fixtures.

| Fixture with executed source reads | Reads | Base receivers native / tier 0 | Base forwarders native / tier 0 | Base descriptor-helper entries native / tier 0 |
| --- | --- | --- | --- | --- |
| app-eventloop | 4,170 | 4,170 / 4,170 | 0 / 0 | 6,814 / 6,814 |
| app-proxy | 7,798 | 11,536 / 7,633 | 0 / 0 | 8,120 / 8,120 |
| handlebars | 83,092 | 81,329 / 41,027 | 0 / 0 | 108 / 108 |
| jquery | 114 | 40 / 40 | 0 / 0 | 0 / 0 |
| tooling-source-map | 22,168 | 154,788 / 154,788 | 0 / 0 | 0 / 0 |
| tooling-terser | 342 | 570 / 567 | 0 / 0 | 342 / 342 |
| tooling-typescript-transpile | 4 | 5 / 4 | 0 / 0 | 0 / 0 |
| tooling-uglify | 1,214 | 1,375 / 1,370 | 0 / 0 | 1 / 1 |
| zoo-raytrace | 66,594 | 0 / 66,594 | 66,594 / 0 | 0 / 160,717 |

| Fixture | Sites | JS reads | Native M instructions | Native ms | Δ ins | Tier 0 M instructions | Tier 0 ms | Δ ins |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| app-async | 0 | 0 | 158.75 → 158.74 | 10.58 → 10.55 | -0.0% | 277.20 → 277.34 | 17.48 → 17.64 | +0.1% |
| app-classes | 0 | 0 | 262.78 → 262.76 | 16.32 → 15.42 | -0.0% | 545.59 → 546.07 | 31.12 → 31.48 | +0.1% |
| app-eventloop | 2 | 4,170 | 325.93 → 277.53 | 22.66 → 18.33 | -14.8% | 782.00 → 733.45 | 46.78 → 43.47 | -6.2% |
| app-functional | 0 | 0 | 390.02 → 390.86 | 23.44 → 23.78 | +0.2% | 1245.20 → 1246.44 | 70.86 → 73.68 | +0.1% |
| app-generators | 0 | 0 | 1198.98 → 1199.01 | 66.99 → 69.22 | +0.0% | 1343.34 → 1342.76 | 78.13 → 78.15 | -0.0% |
| app-json | 0 | 0 | 1226.92 → 1226.92 | 75.73 → 72.51 | -0.0% | 1933.36 → 1934.73 | 118.33 → 116.60 | +0.1% |
| app-mapset | 0 | 0 | 583.82 → 583.83 | 31.65 → 31.57 | +0.0% | 1748.81 → 1751.64 | 90.17 → 90.89 | +0.2% |
| app-number | 0 | 0 | 665.31 → 664.59 | 38.74 → 38.90 | -0.1% | 1962.16 → 1963.26 | 98.54 → 100.32 | +0.1% |
| app-objects | 0 | 0 | 351.82 → 337.70 | 20.00 → 18.40 | -4.0% | 684.14 → 670.83 | 38.17 → 37.58 | -1.9% |
| app-proxy | 2 | 7,798 | 575.68 → 563.68 | 35.06 → 33.82 | -2.1% | 1133.32 → 1114.81 | 68.38 → 69.25 | -1.6% |
| app-templating | 0 | 0 | 915.48 → 915.48 | 51.42 → 51.77 | +0.0% | 3320.78 → 3329.11 | 161.34 → 167.13 | +0.3% |
| app-text | 0 | 0 | 794.79 → 794.79 | 44.65 → 44.20 | +0.0% | 1674.35 → 1676.54 | 88.45 → 92.54 | +0.1% |
| app-typedarray | 0 | 0 | 1649.90 → 1649.90 | 76.64 → 80.07 | -0.0% | 5541.80 → 5545.56 | 270.56 → 268.42 | +0.1% |
| app-vdom | 0 | 0 | 631.39 → 631.37 | 34.98 → 35.19 | -0.0% | 2104.40 → 2107.32 | 110.17 → 113.36 | +0.1% |
| handlebars | 26 | 83,092 | 1457.57 → 1430.21 | 117.75 → 115.99 | -1.9% | 3082.18 → 3057.21 | 192.25 → 190.48 | -0.8% |
| jquery | 53 | 114 | 104.03 → 103.99 | 629.13 → 631.61 | -0.0% | 59.83 → 59.82 | 10.66 → 10.24 | -0.0% |
| tooling-acorn | 2 | 0 | 4765.79 → 4739.58 | 311.09 → 316.27 | -0.5% | 11496.30 → 11484.54 | 686.14 → 724.54 | -0.1% |
| tooling-babel-parser | 0 | 0 | 5811.06 → 5809.33 | 391.44 → 385.13 | -0.0% | 14607.06 → 14614.92 | 930.41 → 896.07 | +0.1% |
| tooling-csso | 1 | 0 | 5006.36 → 4606.77 | 308.64 → 302.79 | -8.0% | 15774.70 → 15384.40 | 934.77 → 929.42 | -2.5% |
| tooling-esprima | 6 | 0 | 5872.15 → 5842.12 | 361.71 → 357.86 | -0.5% | 14195.30 → 14177.75 | 767.55 → 793.14 | -0.1% |
| tooling-marked | 0 | 0 | 717.42 → 717.42 | 48.40 → 41.61 | +0.0% | 1175.49 → 1175.71 | 70.26 → 67.08 | +0.0% |
| tooling-postcss | 2 | 0 | 1598.54 → 1598.45 | 102.30 → 102.68 | -0.0% | 4735.97 → 4736.49 | 260.42 → 260.41 | +0.0% |
| tooling-prettier | 6 | 0 | 5168.88 → 4933.72 | 338.24 → 331.86 | -4.5% | 13466.54 → 13235.24 | 832.85 → 833.84 | -1.7% |
| tooling-source-map | 1 | 22,168 | 3818.01 → 3818.01 | 202.96 → 204.73 | -0.0% | 9847.62 → 9866.72 | 514.22 → 521.70 | +0.2% |
| tooling-terser | 3 | 342 | 4102.86 → 4084.47 | 243.45 → 240.75 | -0.4% | 8912.84 → 8902.85 | 532.52 → 543.73 | -0.1% |
| tooling-typescript-transpile | 2 | 4 | 1109.60 → 1107.45 | 88.13 → 80.58 | -0.2% | 5025.58 → 5029.50 | 328.97 → 333.27 | +0.1% |
| tooling-uglify | 1 | 1,214 | 7268.18 → 7265.16 | 446.52 → 429.11 | -0.0% | 15217.08 → 15224.07 | 932.23 → 910.37 | +0.0% |
| zoo-crypto | 0 | 0 | 772.18 → 772.18 | 34.75 → 35.58 | +0.0% | 3411.58 → 3413.44 | 172.56 → 179.28 | +0.1% |
| zoo-deltablue | 0 | 0 | 52.57 → 52.16 | 2.80 → 2.75 | -0.8% | 161.86 → 161.63 | 9.75 → 9.85 | -0.1% |
| zoo-navier-stokes | 0 | 0 | 577.56 → 577.56 | 25.64 → 25.30 | +0.0% | 2682.39 → 2684.11 | 122.87 → 125.77 | +0.1% |
| zoo-raytrace | 1 | 66,594 | 314.21 → 253.93 | 17.94 → 14.49 | -19.2% | 909.96 → 604.29 | 58.65 → 36.38 | -33.6% |
| zoo-richards | 0 | 0 | 28.61 → 28.61 | 1.36 → 1.35 | +0.0% | 81.52 → 81.52 | 4.49 → 4.52 | +0.0% |
| zoo-splay | 0 | 0 | 2118.39 → 2118.39 | 157.15 → 150.24 | +0.0% | 4774.06 → 4777.04 | 320.42 → 316.58 | +0.1% |

| Sum of fixture medians | Native instructions | Native time | Tier 0 instructions | Tier 0 time |
| --- | --- | --- | --- | --- |
| Candidate change | -1.46% | -1.46% | -0.65% | +0.19% |

RayTrace has one executed source site, the Prototype constructor forwarder. It accounts for 66,594 reads. Its checked scene took 19.2% fewer native instructions and 33.6% fewer interpreted instructions. The event-loop fixture's two sites execute 4,170 times and its instructions fell 14.8% and 6.2%. Handlebars reads the binding 83,092 times but benefits less (1.9% and 0.8%). A read of the binding does not imply a two-element slice. The 53 sites inside the jQuery payload executed 114 reads during CodeLoad, with no instruction change at the displayed precision. The virtual-DOM and class fixtures had zero source reads and changed by at most 0.1% in instructions. Across the 33 fixtures, the sum of the per-fixture instruction medians fell 1.46% natively and 0.65% in tier 0. Elapsed time fell 1.46% natively and rose 0.19% in tier 0. The current-thread counter excludes compiler-worker instructions when the driver itself creates native code.

## Zoo gate

53/54 comparisons passed using `cand-d8391dba-ferroscript`. The gate flagged splay.score (-6.6%).

| Zoo workload | Execution instructions | Score | Wasm bytes | Compile CPU seconds | Native compilation instructions |
| --- | --- | --- | --- | --- | --- |
| richards | 681,462,792 → 681,446,624 | 3,248 → 3,195 | 1,565,443 → 1,569,166 | 0.431 → 0.428 | 75,713,163,107 → 75,990,928,621 |
| deltablue | 869,349,024 → 869,075,979 | 3,223 → 3,180 | 1,587,950 → 1,591,673 | 0.444 → 0.436 | 76,408,869,182 → 76,699,516,278 |
| crypto | 850,031,808 → 849,913,790 | 3,599 → 3,506 | 1,698,634 → 1,702,378 | 0.468 → 0.475 | 80,434,140,795 → 80,724,803,055 |
| raytrace | 888,828,942 → 776,194,130 | 6,240 → 7,194 | 1,601,639 → 1,605,475 | 0.454 → 0.451 | 76,928,702,081 → 77,243,143,808 |
| navier-stokes | 1,643,222,804 → 1,643,229,718 | 7,109 → 7,150 | 1,565,982 → 1,569,707 | 0.425 → 0.433 | 75,839,966,885 → 76,143,218,957 |
| splay | 664,746,976 → 664,751,132 | 5,696 → 5,321 | 1,127,157 → 1,130,880 | 0.394 → 0.408 | 75,436,142,354 → 75,742,236,296 |

Splay's fixed driver executed 664,746,976.5 → 664,751,131.5 user instructions (+0.00063%). The Wasm images grew by 3,723 bytes and have different hashes. Splay contains no executed source-level `arguments` reads. To test the score change independently, we recompiled each branch's score module, verified both hashes against the gate, warmed each, then ran eight alternating pairs on CPU 2 with the same 8 MiB heap. The baseline scores were 4,321, 4,710, 5,251, 5,313, 4,791, 4,898, 5,171 and 5,166. The candidate scored 4,653, 4,130, 5,028, 5,338, 5,014, 5,330, 5,216 and 5,381. The paired-run medians were 5,032 → 5,122 (+1.8%). The original score miss remains in the gate result. The repeat did not reproduce a slowdown. RayTrace's fixed gate driver used 12.7% fewer instructions and its score rose 15.3%.

## Validation

The JavaScript regression suite passed all 912 fixtures. The library suite passed 717 tests (42 ignored), and all 29 CLI tests passed. The initial library-test compile found two existing scalar verifier tests that still passed the previous proof-state type. Commit `d14d3932` updates their test setup. No tests had executed in that invocation. The counts above are from the completed run.

Node 24.16.0 supplied the expected output for `tests/js/arguments-compact-consumers.js`. The extra linked-build depth comparison used a maximum call depth of 16 at both tier thresholds. An ordinary and a passive arguments forwarder agreed at all 30 recursion depths in each configuration, with 5 successful returns and 25 caught RangeErrors. The regression also exercises repeated throws so a leaked logical depth would affect subsequent calls.

Both linked interpreter corpus runs used the encode cross-check.

| Threshold | Cases | Interpreter entries | Compilations | Failures |
| --- | --- | --- | --- | --- |
| 2 | 1,824 | 132,656 | 9,782 | 0 |
| infinity | 1,824 | 26,818,779 | 0 | 0 |

The repository path check passed with `python3 scripts/agents.py check --path .`.
