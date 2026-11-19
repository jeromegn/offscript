# Plain calls in a linked page and a Script runtime

In a warmed linked Browser child, one iteration of `sink = trivial(i)` fell from 212 to 131 native instructions and from 777 to 517 interpreted instructions, relative to integration `007d62a1`. The empty loops cost 28 and 163 on the candidate. A callback parameter costs 165 and 544; an own method costs 173 and 628. The call changes kept all 14 applications within 0.3% of their merged parent (`22e4bd77`). Relative to the earlier integration parent, interpreted typed-array is 0.32% higher. [Full call and application tables](#measurements-after-the-integration-merge)

The handover figures below preserve the original `8f43c6a2` comparison. The merged measurements use rebuilt binaries, the same fixtures in both runtimes, and the integration method cache.

## Handover measurements and controls

The reference is integration commit `8f43c6a2`. The probe instantiates an actual Browser runtime, calls `page_init`, creates and enters a child realm, and links a classic script and an independent measurement driver through the embedding API. The Script comparison uses the same link protocol in the first realm of a Script runtime. Each site gets its own Store. The normal driver calls the measured loop once for 40 warm-up iterations, then measures three 8,192-iteration calls. Top-level rows run the loop in the driver script itself. Each sample for these rows re-enters the same linked driver. Native uses eager compiled units. Tier 0 uses lazy units with the threshold set to infinity and one-function batches. The probe enables host-side lazy-compilation telemetry. That records compiler events and is separate from the opt-in source-sampling interpreter. The entry counter distinguishes logical interpreted calls, including returns handled inside the caller, from compiled calls. For the declaration loop it increments 8,193 versus zero in native. This is a guest-to-guest call inside a single host entry.

Values below are median retired user instructions on the measuring thread divided by iterations, rounded at display. Fixed driver-entry work is included. The CPU was a Ryzen 9 7950X, pinned to CPU 9. For application wall time, each of the three samples is a fresh Store. The baseline and candidate batches ran at different times. Per-row instructions are considerably more repeatable than elapsed time. Allocating rows include the actual collections that occurred during each sample.

| Driver row | Browser native | Script native | Browser tier 0 | Script tier 0 |
| --- | --- | --- | --- | --- |
| empty | 28 → 28 | 28 → 28 | 189 → 189 | 189 → 189 |
| store | 138 → 138 | 138 → 138 | 339 → 340 | 339 → 340 |
| declare | 212 → 183 | 212 → 183 | 787 → 626 | 782 → 626 |
| const-expr | 298 → 216 | 298 → 216 | 816 → 655 | 811 → 655 |
| const-arrow | 298 → 216 | 298 → 216 | 802 → 739 | 797 → 734 |
| capture | 255 → 255 | 255 → 255 | 1,205 → 1,057 | 1,200 → 1,057 |
| callback | 252 → 252 | 252 → 252 | 720 → 611 | 715 → 606 |
| own | 339 → 263 | 339 → 263 | 887 → 738 | 882 → 738 |
| proto | 355 → 279 | 355 → 279 | 905 → 758 | 900 → 758 |
| zero | 169 → 146 | 169 → 146 | 1,229 → 748 | 1,224 → 743 |
| three | 278 → 255 | 278 → 255 | 879 → 864 | 874 → 859 |
| six | 475 → 475 | 475 → 475 | 1,017 → 1,002 | 1,012 → 997 |
| few | 206 → 183 | 206 → 183 | 774 → 611 | 769 → 611 |
| extra | 278 → 255 | 278 → 255 | 879 → 864 | 874 → 859 |
| this | 292 → 281 | 292 → 281 | 1,417 → 846 | 1,412 → 841 |
| rest | 753 → 753 | 753 → 753 | 2,771 → 2,721 | 2,732 → 2,682 |
| default-hit | 209 → 186 | 209 → 186 | 1,816 → 1,797 | 1,811 → 1,792 |
| default-used | 170 → 146 | 170 → 146 | 1,775 → 1,769 | 1,770 → 1,764 |
| discard | 133 → 110 | 133 → 110 | 562 → 401 | 557 → 401 |
| local-control | 65 → 65 | 65 → 65 | 235 → 235 | 235 → 235 |
| local-declare | 133 → 110 | 133 → 110 | 591 → 430 | 586 → 430 |
| local-const | 230 → 141 | 230 → 141 | 620 → 459 | 615 → 459 |
| local-callback | 180 → 180 | 180 → 180 | 524 → 415 | 519 → 410 |
| local-own | 269 → 188 | 269 → 188 | 691 → 542 | 686 → 542 |
| local-proto | 285 → 204 | 285 → 204 | 709 → 562 | 704 → 562 |
| top-empty | 210 → 210 | 210 → 210 | 698 → 702 | 698 → 702 |
| top-store | 299 → 299 | 299 → 299 | 1,031 → 1,037 | 1,031 → 1,037 |
| top-declare | 431 → 431 | 431 → 431 | 1,387 → 1,378 | 1,382 → 1,373 |
| top-unit | 376 → 352 | 376 → 352 | 1,387 → 1,378 | 1,382 → 1,373 |

`declare` calls a top-level declaration from inside a function. `const-expr` and `const-arrow` read top-level lexical bindings. `capture` closes over a binding in the enclosing invocation. `callback` reads a parameter. `own` and `proto` read an object from a global, perform an actual method Get, and call the resulting value. `this` returns the receiver. `three`, `six` and `extra` deliberately pass the same loop index repeatedly. `few` reads an absent third actual. `rest` creates and uses the rest array. `default-hit` passes an argument and `default-used` evaluates the default. `discard` evaluates the call without writing a result. `local-*` retain the last result in a local and publish it once after the loop. In the four `top-*` scripts the loop counter and bound are globals. `top-declare` calls a function installed by an earlier script. `top-unit` puts the function in the same script as the call.

### What counts as a call

| Call site | Native over empty | Tier 0 over empty | Native over matched store | Tier 0 over matched store |
| --- | --- | --- | --- | --- |
| declare | 184 → 155 | 598 → 437 | 74 → 45 | 448 → 286 |
| const-expr | 270 → 188 | 627 → 466 | 160 → 78 | 477 → 315 |
| const-arrow | 270 → 188 | 613 → 550 | 160 → 78 | 463 → 399 |
| own | 311 → 235 | 698 → 549 | 201 → 125 | 548 → 398 |
| proto | 327 → 251 | 716 → 569 | 217 → 141 | 566 → 418 |
| callback | 224 → 224 | 531 → 422 | 114 → 114 | 381 → 271 |

The empty loop reproduces the reported 28 native and approximately 187 interpreted instructions (189 on this build). Round one's **406** subtracted a loop **storing the same value to the same global**. That subtraction on this baseline gives 448. Subtracting the empty loop instead gives 598. Of the 192 instructions between 406 and 598, 150 come from including the store and 42 from the difference between revisions and fixtures. The differential instruction counts are reported with the merged measurements below. The earlier measurements used different loop bytecode, guard code and global-binding helpers. The 94-instruction Script estimate is also workload dependent. With the same code, tier and result consumer, both runtimes execute the same native paths here. [Earlier loop and call measurements](page-tiers.md)

The user's absolute targets are relative to an empty loop. Writing the result to the global already adds 110 native or 151 interpreted instructions. That alone exceeds the native target for a declaration and for a method. In a local-result loop, the incremental declaration costs 45 native and 195 interpreted over the corresponding local store. The actual local-result iteration is 82 native or 241 interpreted over empty. An own method in that loop costs 160 native or 353 interpreted over empty. A prototype method costs 176 or 373. A callback parameter costs 152 or 226. The full global-result callback costs 224 native and 422 interpreted over empty. This is within 20% of the interpreted declaration cost and outside 20% of the native declaration cost.

To reach the global-result targets, the next work would need to combine the saved global Reference and conditional write in the caller, and retain a guarded reference to the actual global binding across loop iterations where re-entry or accessors can invalidate it. A native method also needs cheaper method lookup and a cheaper result representation. A generic register callback has no statically known code index, and still pays the scalar frontend. The physically separate driver needs a published callable entry or actual site feedback to obtain the same direct call as a same-unit declaration.


## Handover implementation and memory

* Native compilation recognizes the emitted NamedEvaluation and constant-binding declaration of an anonymous function or receiver-independent arrow. A literal such as `{m: trivial}` also supplies a compile-time method hint. Conflicting initializer predictions are suppressed. A fresh typed comparison uses the code identity, flags and realm of the **loaded** closure. Two closures sharing code still pass their own Scope. A replacement, proxy, bound function, class constructor or foreign target uses dynamic dispatch. The new predictions and the inline guard are restricted to loops in linked code. The initial unrestricted version grew the Babel parser unit by 8.1%. A shared guard remains available for existing direct predictions at other sites.
* Tier 0 borrows an input register only when ordinary lexical resolution proves that it contains the evaluated operand. A local callee is borrowed across argument evaluation only when all the arguments are inert reads or literals. Consecutive local arguments can use the caller's existing window. Other arguments reserve their actual width, and scratch-owning intrinsic or direct-eval prefixes retain their full temporary space. The scalar bridge reads only the supplied slots and pads with undefined. The generic vector builder creates vectors of up to six values directly in their final allocation. No input slot belonging to the caller is cleared or overwritten.
* A placed, simple, scope-free body whose operations cannot observe the original JSArgs may receive parameters directly in its own pushed window. It takes the live closure Scope. Missing parameters stay undefined, surplus arguments can be dropped for such a body. Only this path uses the shared empty argument vector inside the body. Self-tail calls and bodies using mapped or escaped arguments, rest, defaults, dynamic scope, generators, async state or unsupported operations retain the full protocol. A certified pure return can read its result in the caller's dispatch without pushing a callee window. Full frames still recursively enter the interpreter. This keeps exception cleanup, suspension, recursion depth and stack sampling on their existing paths.
* A three-byte Store immediately before an ordinary Call may become PrimeCallee. After priming it tries the projection on the freshly evaluated value in the accumulator. It checks the live function, current directory/record, realm and kind, available window, call budget, receiver, threshold and return operand. Any mismatch restores Store in place. The following Call then handles the original value. Quickening stores only an opcode in unit bytecode. Re-entry or code shared across realms can change which equivalent path a later invocation takes. No callee, Scope, raw GC pointer or installed-code pointer is cached. A hit clears the private saved-callee slot.
* A logical interpreted call still advances `fs_tier0_entries`. A finite threshold uses the existing saturating heat and feedback policy. At a threshold crossing a caller can resume ordinary dispatch and see a newly installed native entry on that call. Queued or infinite-threshold records skip the heat update. From the no-epoch Browser machine code, the ordinary finite-threshold path through `fs_tier0_cold` is 46 instructions, excluding its call site. The split is 23 through the count test, six to advance the count and check the start of the feedback window, four to check its end, four to return eligibility and nine to restore registers and return. This is a static path count for an unsaturated count outside the two boundaries. Keeping the exact first and last 64-call feedback boundaries matters for the native code subsequently installed. A cheaper count-down would need to preserve these events and unify caller ticks with the back-edge and other-entry ticks for the same record. Profiling is decided when generating the runtime. With source sampling enabled the frame-eliding path is disabled, which preserves the callee's source token. With it off there is no per-call profile import or runtime sampling toggle.

The guest header remains **36 bytes per interpreted function**. Two eligibility bits occupy the existing flags word. The host emitter tracks eligibility during compilation. An ordinary Call remains **12 bytes per site**, including its existing operands and site data. PrimeCallee and ProbeCallee both replace the same existing **3-byte Store**. Additional per-site persistent memory and GC roots are **zero**. An avoided Load/Store pair saves six bytecode bytes. A borrowed window also avoids the unused padding up to four temporary root slots in an ordinary short call. Root registers still come from the bounded per-Store table (maximum 65,536 slots), with the same release on window pop and overflow path. The optimization retains no argument buffer beyond the call. The unit table measures the extra Wasm and native compilation cost.

The linked Browser runtime grows from 2,161,702 to 2,162,742 Wasm bytes (+1,040). Its no-epoch native text is 10,235,904 → 10,244,096 bytes (+8 KiB), and the serialized image is 14,985,488 → 14,993,680. The compiled dispatch symbol is 127,616 → 135,072 bytes in both runtimes. Its prologue reserves 1,024 → 1,008 stack bytes without epoch instrumentation. With epochs the Browser dispatcher grows from 136,112 to 140,576 bytes and reserves 688 bytes in both builds. These are fixed shared runtime and machine-stack costs. Resident memory depends on which code is touched.

## Call paths after the handover

Generate the call fixtures with `python3 bench/call-cost.py target/call-fixtures`. Build the probe with `scripts/agent-cargo.sh build --example interp_props`. The probe arguments are `child|script native|inf target/call-fixtures [row]`. Native measurements use `FERROSCRIPT_EVAL_TIER0=0 FERROSCRIPT_TIER_THRESHOLD=0`; interpreter measurements use `FERROSCRIPT_EVAL_TIER0=1 FERROSCRIPT_TIER_THRESHOLD=inf`. Set `FERROSCRIPT_PROP_EPOCH=1` for the interruption comparison. For a differential instruction trace, generate two more fixture directories with `--iterations 1` and `--iterations 2` and pass both to `bench/call-cost-trace.py` with the binary, realm, tier and output TSV. For an older binary, supply its `src/tier0.rs` with `--opcode-source` so bytecode labels match that runtime.

The handover branch supplied a benchmark, differential native instruction traces, a bounded loop-site predictor, a feedback-window correction and a pending-promotion fixture. Rebuilding the handover reproduced the native declaration at 183. The linked child interpreter measured 633 with a 187-instruction empty control. The fixture's expected output was missing its last line. The corrected file comes from Node. In the integration merge the literal-apply, own-query and descriptor prefixes retain their own temporary registers. Ordinary calls can borrow registers. Compiled and interpreted method Gets both use the integration branch's property site.

| Site | Finding the callee and passing values |
| --- | --- |
| Top-level declaration | A per-name binding record in the compiled unit checks the current realm's epoch. A read fetches the current value from the data property. A JavaScript callee predicted in the unit has a code-index guard on the loaded closure. Tier 0 can quicken a confirmed global data read in place. It checks the live way, name, epoch, property pointer and value kind on every hit. |
| Top-level lexical function or arrow | The read checks the cached lexical slot, name and initialization state. A prediction never substitutes for reading the binding. A lexical-this arrow can use the ordinary scalar convention when the function cannot observe its receiver. |
| Captured function and parameter callback | Captured values come from the invocation's lexical Scope. A parameter can already be in a register. The caller evaluates the actual target. In a native loop a local scalar entry tests Function kind, plain/context flags and realm before dispatching the one argument to the target's own code and Scope. A dynamic callee can change on every iteration. |
| Own or inherited method | The receiver is evaluated once. At guarded same-unit native calls the compact hit loads from the live slot. The shared 32-byte site validates layout, and for an inherited read it validates the first prototype and mutation epoch. Up to eight such loop sites per caller can inline that proof. Other representations and misses call the integration method reader. Method replacement is visible on the next call. |
| Zero, one or several arguments | An eligible interpreted callee receives its parameters in a bounded register window. Multiple consecutive arguments copy in bulk; a sequence of the same side-effect-free register can fill the argument window with one instruction. A zero-actual, scope-free call can use the empty JSArgs singleton even when the callee observes the count. Missing parameters start undefined. A general call, a spread or an observable rest object still receives its actual count and values. |
| Rest and defaults | A function that only returns its rest length can compute that count from the actual argument count. No rest array escapes. A body returning a parameter with a constant numeric initializer can project the supplied value and substitute the initializer only for undefined. Side-effectful defaults, escaping rest arrays, mapped arguments and pattern binding retain the full path. |
| Discard, this and nested calls | Discard removes the sink write. An eligible receiver-independent interpreted body omits receiver conversion. A body reading this performs the ordinary conversion, including sloppy boxing. Nested bodies that may execute script still push a frame. Genuine exceptions unwind the original cleanup path. |

A native return of one argument can be projected only when the certified body contains local moves, the compiler's empty arguments marker and a return. The call still checks the live callee and available call budget. All operands have already been evaluated. A non-projected scalar entry accounts for depth as before. Caller and callee in the same realm already share its globals. An exceptional kind or foreign realm falls back to ordinary call dispatch, with its entry and exit protocol. A cross-realm callback receives its own realm's sloppy receiver. The native optimizer models neither a bound function's target nor a proxy trap as a projected body.

The ordinary interpreter Call checks the trampoline, source identity, directory entry, kind, active realm and depth budget. A projected return reads the register and increments the logical call counter without creating a physical activation. Feedback collection, the first threshold crossing and pending installation preserve the normal heat schedule. Profiling-enabled runtimes disable this projection, so a stack sample inside a callee still carries its source identity. The interpreter can pass a non-interpreted Function it just loaded to the scalar bridge without a second lookup in the register table. A register load before a loop comparison shares the comparison's dispatch, retaining its original PC and backward-edge heat.

| Helper in the embedding profile | Work on a plain interpreted call |
| --- | --- |
| `fs_tier0_push` | Reserves a slice of the Store's GC register table and writes the activation's size, source descriptor, record and PC into the side table. Growing the bounded register table is cold. A projected return skips the reservation. |
| `fs_tier0_pop` | Clears that slice of GC roots and restores the old register top. Both throws and returns from a full activation release it. |
| `fs_tier0_init` | Installs parameters and, when needed, the invocation Scope, lexical declarations and mapped arguments. A passed register window copies only the supplied formals. The zero-argument case needs no copies. |
| `fs_tier0_call_vector` | Materializes JSArgs from the caller's registers for a callee that needs the original vector. Simple projections and eligible same-tier windows skip it. |
| `fs_tier0_read_slot` | Walks to the correct captured environment and reads its actual slot, checking initialization. A placed shallow capture can execute directly in the ReadSlot handler. Dynamic resolution retains its by-name path. |
| `fs_call_scalar` | Handles callable classification, receiver convention, arity and cross-realm/context changes for the general scalar ABI. Known native targets and eligible local callback entries bypass the general frontend. |

A JS global assignment resolves its Reference before evaluating the call and writes through that saved Reference afterwards. A re-entrant argument expression, setter, deletion or realm change can invalidate the property record between these steps. Up to eight names per unit can specialize a loop read or write. In a tiered batch this requires both selected reads and selected writes. Read-only deferred batches keep their single shared reader. The loop helpers refill the existing per-name root only on a miss. A validated data hit in the same epoch reads or writes the property directly. Interpreter capture placement can remove resolution when the enclosing mutable slot is known. A global destination checks the saved environment, current epoch, name and writable data attributes at the write.

## Measurements after the integration merge

The integration reference is `007d62a1`. The handover column uses a rebuilt `a8d2b5fd`. The native units were compiled eagerly and the interpreted units ran with an infinite threshold. PMU samples cover guest execution on the page thread, including any GC on that thread. All call cells include the store and loop unless the row explicitly omits them.


| Row | Browser native | Script native | Browser interpreter | Script interpreter |
| --- | ---: | ---: | ---: | ---: |
| arithmetic | 243 → 238 → 192 | 243 → 238 → 192 | 1,411 → 1,264 → 1,134 | 1,407 → 1,259 → 1,130 |
| callback | 252 → 252 → 165 | 252 → 252 → 165 | 709 → 609 → 544 | 705 → 604 → 540 |
| capture | 255 → 255 → 171 | 255 → 255 → 171 | 1,195 → 1,065 → 524 | 1,191 → 1,065 → 524 |
| consecutive-six | 259 → 259 → 229 | 259 → 259 → 229 | 1,002 → 633 → 517 | 998 → 633 → 517 |
| consecutive-three | 170 → 145 → 110 | 170 → 145 → 110 | 867 → 633 → 517 | 863 → 633 → 517 |
| const-arrow | 298 → 216 → 164 | 298 → 216 → 164 | 793 → 664 → 579 | 789 → 664 → 579 |
| const-expr | 298 → 216 → 164 | 298 → 216 → 164 | 806 → 662 → 579 | 802 → 662 → 579 |
| declare | 212 → 183 → 131 | 212 → 183 → 131 | 777 → 633 → 517 | 773 → 633 → 517 |
| default-hit | 209 → 186 → 139 | 209 → 186 → 139 | 1,808 → 1,786 → 517 | 1,804 → 1,781 → 517 |
| default-used | 170 → 146 → 118 | 170 → 146 → 118 | 1,768 → 1,794 → 548 | 1,764 → 1,789 → 548 |
| discard | 133 → 110 → 91 | 133 → 110 → 91 | 553 → 409 → 372 | 549 → 409 → 372 |
| empty | 28 → 28 → 28 | 28 → 28 → 28 | 186 → 187 → 163 | 186 → 187 → 163 |
| extra | 278 → 255 → 129 | 278 → 255 → 129 | 867 → 860 → 650 | 863 → 855 → 646 |
| few | 206 → 183 → 114 | 206 → 183 → 114 | 764 → 618 → 507 | 760 → 618 → 507 |
| local-callback | 180 → 180 → 124 | 180 → 180 → 124 | 514 → 414 → 413 | 510 → 409 → 409 |
| local-const | 230 → 141 → 126 | 230 → 141 → 126 | 611 → 467 → 466 | 607 → 467 → 466 |
| local-control | 65 → 65 → 48 | 65 → 65 → 48 | 231 → 233 → 210 | 231 → 233 → 210 |
| local-declare | 133 → 110 → 93 | 133 → 110 → 93 | 582 → 438 → 404 | 578 → 438 → 404 |
| local-own | 258 → 188 → 133 | 258 → 188 → 133 | 681 → 549 → 515 | 677 → 549 → 515 |
| local-proto | 281 → 204 → 154 | 281 → 204 → 154 | 705 → 569 → 538 | 701 → 569 → 538 |
| nested-plain | 349 → 344 → 296 | 349 → 344 → 296 | 1,831 → 1,523 → 1,383 | 1,823 → 1,518 → 1,379 |
| own | 325 → 263 → 173 | 325 → 263 → 173 | 876 → 744 → 628 | 872 → 744 → 628 |
| proto | 348 → 279 → 194 | 348 → 279 → 194 | 900 → 764 → 651 | 896 → 764 → 651 |
| rest | 753 → 753 → 158 | 753 → 753 → 158 | 2,769 → 2,705 → 684 | 2,731 → 2,666 → 680 |
| six | 475 → 475 → 288 | 475 → 475 → 288 | 1,002 → 998 → 662 | 998 → 993 → 658 |
| store | 138 → 138 → 87 | 138 → 138 → 87 | 335 → 337 → 316 | 335 → 337 → 316 |
| this | 286 → 281 → 194 | 286 → 281 → 194 | 1,406 → 841 → 738 | 1,402 → 836 → 734 |
| three | 278 → 255 → 129 | 278 → 255 → 129 | 867 → 860 → 650 | 863 → 855 → 646 |
| top-declare | 431 → 431 → 306 | 431 → 431 → 306 | 1,378 → 1,367 → 1,213 | 1,374 → 1,362 → 1,209 |
| top-empty | 210 → 210 → 159 | 210 → 210 → 159 | 695 → 695 → 664 | 695 → 695 → 664 |
| top-store | 299 → 299 → 216 | 299 → 299 → 216 | 1,027 → 1,027 → 929 | 1,027 → 1,027 → 929 |
| top-unit | 376 → 352 → 256 | 376 → 352 → 256 | 1,378 → 1,367 → 1,213 | 1,374 → 1,362 → 1,209 |
| zero | 169 → 146 → 114 | 169 → 146 → 114 | 1,222 → 743 → 613 | 1,218 → 738 → 609 |

### Applications and unit compilation

The application driver executes one fixed workload per warmed Store. Times are milliseconds on the pinned core. The native compilation column measures the call to `units::script_module`, including cache handling. Unit sizes are complete independent Wasm modules.

| Workload | Native M instructions | Native ms | Interpreted M instructions | Interpreted ms | Unit Wasm B | Native compilation ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| app-async | 160.32 → 160.14 (-0.11%) | 22.90 → 16.74 | 278.51 → 271.58 (-2.49%) | 26.79 → 18.11 | 136,009 → 137,575 | 287.8 → 256.1 |
| app-classes | 262.42 → 262.01 (-0.16%) | 34.56 → 17.17 | 549.22 → 541.77 (-1.36%) | 33.80 → 32.43 | 139,632 → 140,897 | 294.7 → 195.6 |
| app-eventloop | 280.70 → 276.51 (-1.49%) | 19.02 → 19.51 | 731.49 → 715.08 (-2.24%) | 46.02 → 45.89 | 118,533 → 123,221 | 171.5 → 145.4 |
| app-functional | 473.77 → 475.06 (+0.27%) | 326.95 → 319.40 | 1253.32 → 1248.27 (-0.40%) | 77.80 → 74.11 | 112,665 → 112,994 | 152.5 → 139.5 |
| app-generators | 1200.11 → 1199.26 (-0.07%) | 79.22 → 69.70 | 1342.67 → 1320.24 (-1.67%) | 81.99 → 78.52 | 163,163 → 164,389 | 278.1 → 280.9 |
| app-json | 1226.25 → 1226.10 (-0.01%) | 113.46 → 76.36 | 1937.03 → 1905.78 (-1.61%) | 124.57 → 121.24 | 66,443 → 67,790 | 100.4 → 81.4 |
| app-mapset | 572.05 → 571.65 (-0.07%) | 42.68 → 33.26 | 1714.09 → 1678.70 (-2.06%) | 91.82 → 89.49 | 89,585 → 90,278 | 142.2 → 105.4 |
| app-number | 661.61 → 656.47 (-0.78%) | 39.86 → 38.68 | 1983.83 → 1981.72 (-0.11%) | 115.61 → 101.97 | 68,813 → 70,831 | 102.0 → 102.1 |
| app-objects | 348.70 → 342.21 (-1.86%) | 19.84 → 21.73 | 676.86 → 671.53 (-0.79%) | 39.17 → 39.49 | 69,827 → 73,907 | 98.7 → 96.5 |
| app-proxy | 558.98 → 532.21 (-4.79%) | 39.69 → 33.88 | 1107.75 → 1065.72 (-3.79%) | 78.74 → 66.48 | 62,913 → 65,350 | 85.2 → 81.8 |
| app-templating | 909.96 → 905.15 (-0.53%) | 55.94 → 54.11 | 3344.23 → 3214.13 (-3.89%) | 268.50 → 160.54 | 77,573 → 79,808 | 95.1 → 96.0 |
| app-text | 800.61 → 801.78 (+0.15%) | 45.75 → 46.82 | 1682.93 → 1655.32 (-1.64%) | 94.42 → 89.78 | 80,337 → 82,115 | 99.4 → 95.2 |
| app-typedarray | 1641.51 → 1616.11 (-1.55%) | 78.56 → 77.03 | 5594.40 → 5612.30 (+0.32%) | 295.44 → 267.98 | 73,530 → 74,277 | 104.9 → 108.2 |
| app-vdom | 642.00 → 642.39 (+0.06%) | 37.61 → 36.35 | 2113.21 → 2050.21 (-2.98%) | 119.08 → 116.26 | 139,404 → 143,088 | 169.1 → 175.8 |

### Property and callback operations

Instructions per iteration with the same linked driver.

| Row | Native | Interpreter |
| --- | ---: | ---: |
| brand-control | 246 → 186 | 661 → 652 |
| brand-key-only | 265 → 259 | 661 → 670 |
| brand-map-hit | 609 → 603 | 1,982 → 1,812 |
| brand-object-index | 357 → 351 | 1,392 → 1,276 |
| brand-public | 333 → 327 | 697 → 706 |
| brand-symbol | 413 → 407 | 1,518 → 1,402 |
| cb-target | 146 → 107 | 632 → 611 |
| op-absent | 225 → 225 | 420 → 399 |
| op-add | 516 → 516 | 944 → 937 |
| op-allocate | 106 → 106 | 446 → 436 |
| op-dense | 118 → 118 | 288 → 265 |
| op-dict | 99 → 99 | 333 → 312 |
| op-local-write | 30 → 30 | 260 → 242 |
| op-local | 30 → 30 | 231 → 210 |
| op-method | 229 → 125 | 637 → 495 |
| op-one | 114 → 114 | 303 → 282 |
| op-own | 91 → 91 | 281 → 260 |
| op-two | 122 → 122 | 311 → 290 |
| op-write | 112 → 112 | 324 → 305 |
| r1-call | 212 → 131 | 777 → 517 |
| r1-empty | 138 → 87 | 335 → 316 |

### Arguments

Instructions per iteration with the same linked driver.

| Row | Native | Interpreter |
| --- | ---: | ---: |
| sloppy-0-control | 169 → 114 | 1,660 → 707 |
| sloppy-0-escape | 484 → 455 | 1,789 → 1,286 |
| sloppy-0-guarded | 6,446 → 6,343 | 9,721 → 9,277 |
| sloppy-0-slice | 875 → 846 | 2,231 → 1,722 |
| sloppy-2-apply-null | 829 → 782 | 3,332 → 2,882 |
| sloppy-2-apply-this | 830 → 783 | 3,367 → 2,917 |
| sloppy-2-call | 703 → 517 | 3,630 → 3,078 |
| sloppy-2-concat | 2,384 → 2,337 | 4,882 → 4,493 |
| sloppy-2-control | 207 → 137 | 1,865 → 866 |
| sloppy-2-copy | 1,644 → 1,552 | 4,145 → 3,780 |
| sloppy-2-escape | 598 → 551 | 2,035 → 1,626 |
| sloppy-2-formal-index | 395 → 348 | 1,290 → 856 |
| sloppy-2-formal-length | 211 → 140 | 1,310 → 883 |
| sloppy-2-formal-variable-index | 629 → 582 | 2,090 → 1,687 |
| sloppy-2-from | 2,228 → 2,180 | 4,075 → 3,640 |
| sloppy-2-guarded | 1,500 → 1,453 | 5,441 → 5,076 |
| sloppy-2-index | 395 → 348 | 1,290 → 856 |
| sloppy-2-length | 211 → 140 | 1,310 → 883 |
| sloppy-2-literal-slice | 860 → 813 | 2,418 → 2,012 |
| sloppy-2-literal | 298 → 226 | 2,390 → 1,841 |
| sloppy-2-lookups | 872 → 817 | 5,295 → 4,914 |
| sloppy-2-mapped | 1,997 → 1,951 | 5,032 → 4,634 |
| sloppy-2-parameter | 214 → 131 | 1,325 → 849 |
| sloppy-2-pass | 773 → 726 | 3,257 → 2,691 |
| sloppy-2-slice-start | 934 → 887 | 2,521 → 2,106 |
| sloppy-2-slice | 935 → 888 | 2,536 → 2,121 |
| sloppy-2-spread | 1,775 → 1,729 | 3,356 → 2,954 |
| sloppy-2-variable-index | 577 → 530 | 2,043 → 1,640 |
| sloppy-8-control | 374 → 323 | 2,593 → 1,388 |
| sloppy-8-escape | 656 → 605 | 3,514 → 3,126 |
| sloppy-8-guarded | 1,438 → 1,387 | 6,170 → 5,826 |
| sloppy-8-slice | 1,117 → 1,066 | 3,950 → 3,556 |
| strict-0-control | 169 → 114 | 1,656 → 707 |
| strict-0-escape | 480 → 451 | 1,787 → 1,284 |
| strict-0-guarded | 6,418 → 6,315 | 9,695 → 9,252 |
| strict-0-slice | 869 → 840 | 2,227 → 1,718 |
| strict-2-apply-null | 823 → 776 | 3,328 → 2,878 |
| strict-2-apply-this | 824 → 777 | 3,322 → 2,872 |
| strict-2-call | 922 → 733 | 3,630 → 3,078 |
| strict-2-concat | 2,378 → 2,331 | 4,879 → 4,488 |
| strict-2-control | 207 → 137 | 1,861 → 866 |
| strict-2-copy | 1,638 → 1,547 | 4,141 → 3,776 |
| strict-2-escape | 594 → 547 | 2,033 → 1,624 |
| strict-2-formal-index | 389 → 342 | 1,290 → 856 |
| strict-2-formal-length | 211 → 140 | 1,310 → 883 |
| strict-2-formal-variable-index | 623 → 576 | 2,086 → 1,683 |
| strict-2-from | 2,322 → 2,275 | 4,175 → 3,740 |
| strict-2-guarded | 1,493 → 1,446 | 5,438 → 5,071 |
| strict-2-index | 389 → 342 | 1,290 → 856 |
| strict-2-length | 211 → 140 | 1,310 → 883 |
| strict-2-literal-slice | 854 → 807 | 2,414 → 2,008 |
| strict-2-literal | 298 → 226 | 2,386 → 1,841 |
| strict-2-lookups | 1,011 → 958 | 5,291 → 4,908 |
| strict-2-mapped | 569 → 522 | 2,110 → 1,709 |
| strict-2-parameter | 214 → 131 | 1,315 → 849 |
| strict-2-pass | 979 → 932 | 3,300 → 2,734 |
| strict-2-slice-start | 928 → 881 | 2,517 → 2,102 |
| strict-2-slice | 929 → 882 | 2,532 → 2,117 |
| strict-2-spread | 1,771 → 1,725 | 3,354 → 2,954 |
| strict-2-variable-index | 571 → 524 | 2,039 → 1,636 |
| strict-8-control | 374 → 323 | 2,589 → 1,388 |
| strict-8-escape | 652 → 601 | 3,511 → 3,126 |
| strict-8-guarded | 1,431 → 1,380 | 6,166 → 5,822 |
| strict-8-slice | 1,111 → 1,060 | 3,945 → 3,553 |

### Application effects attributable to the call changes

The preceding application table includes the own-query integration as well. These paired instruction changes use the actual merged query parent, `22e4bd77`, with the same workload driver, core and warm-up. The underlying workload contains its own setup and digest. The interpreted typed-array setup calls a zero-argument captured RNG 327,680 times. A split measurement found an extra 38.16 million instructions in setup before the empty-window correction. It is safe to use the shared empty vector when actual count is zero and the body needs neither a fresh Scope nor the block-scope slot. The formal register window starts cleared. A subsequent self-tail iteration with new arguments follows normal initialization.

| Workload | Native | Interpreter |
| --- | ---: | ---: |
| app-async | -0.08% | -2.57% |
| app-classes | -0.05% | -1.48% |
| app-eventloop | -1.48% | -2.66% |
| app-functional | +0.28% | -0.56% |
| app-generators | -0.08% | -1.80% |
| app-json | -0.11% | -1.10% |
| app-mapset | -0.06% | -2.30% |
| app-number | -0.78% | -0.28% |
| app-objects | -0.66% | -0.38% |
| app-proxy | -0.16% | -1.61% |
| app-templating | -0.59% | -4.25% |
| app-text | +0.08% | -1.84% |
| app-typedarray | -1.55% | -0.04% |
| app-vdom | -0.07% | -3.13% |

### Targets and result consumption

The requested denominator is the empty loop. The matched-store subtraction isolates how much the call adds after publishing the same loop index. The local-result loop publishes once after the loop. Controls and operations were measured independently; rounding occurs after subtraction.

| Call | Native over empty | Interpreter over empty | Native over store | Interpreter over store | Native local result over empty | Interpreter local result over empty |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| declare | 103 | 354 | 44 | 201 | 65 | 241 |
| const-expr | 136 | 416 | 77 | 263 | 98 | 303 |
| callback | 137 | 381 | 78 | 228 | 96 | 250 |
| own | 145 | 465 | 86 | 312 | 105 | 352 |
| proto | 166 | 488 | 107 | 335 | 126 | 375 |

One native declaration costs about 44 instructions over the matched global store, but the store itself adds 59 over empty. Together they miss 70. A lexical const adds a slot/name/TDZ check. Reaching 70 while writing the global requires carrying a proven writable property through the pure callee guard and combining the post-call write with that proof. The general RHS must retain the pre-RHS Reference and revalidate after any user code. The native method target also needs to combine the ordinary holder proof and actual callee-code guard; an inherited call additionally validates first-prototype identity and the mutation epoch. Even on the new shared-site path the own and inherited hits differ by about 21 instructions.

Tier 0 still validates the live directory record and registered frame capacity before a projected return. It also performs separate resolve and store work in the caller and advances the logical entry counter. Getting below 300/350 over empty would require specializing the complete lookup, call and result continuation, with a resumable entry for each change of binding, receiver, profiling state or code. The current callback costs about 1.33 times the declaration in native and 1.08 times in the interpreter, using the same empty control. The interpreted callback satisfies the relative 20% target, and both tiers exceed the absolute budgets implied by 70/300. The Script and Browser paths have the same native cost for each measured call. The interpreter child costs zero extra on the projected declaration/const/method paths and four extra instructions on the general same-realm call path.

### Dynamic instruction accounting

The ledger single-steps the warmed guest between the two measurement markers for one and two loop iterations. It subtracts the shorter histogram, preserving signed deltas. These counts include inlined code in the symbol that owns it. PMU medians above remain the throughput measurements. The original baseline ledger is from `8f43c6a2`; the integration PMU is reported separately. A label names a bytecode handler or a generated function. The final column is the sum of everything outside the named groups.

For the native child declaration, all 131 retired instructions in the differential trace belong to the compiled caller. The loop condition and back edge account for 24 + 8. Resolving the sink before the RHS uses 12. Reading the live callee uses 14. The kind, code, combined realm/flags and depth guards use 9 + 4 + 7 + 4. Turning the loop index into a JS value and joining the return uses 21. Validating the sink after the RHS and writing it, including the GC card barrier, uses 28. There is no allocation on this small-integer trace and no call into a separate native callee body. The empty loop itself uses 28, with fewer values live across the back edge.

In tier 0 the same 517 instructions divide into 82 for the loop test, 81 for the increment/back edge, 51 for ResolveSaved, 227 for the fused global data read and projected call, and 76 for the validated saved write. The single stepper assigns the fused call to the dispatch target that entered it. On an own method the split is 90 for the global receiver, 75 for its Get and 173 for ProbeCallee; the first-prototype and epoch checks bring the inherited Get to 98. The corresponding loop and saved-write costs stay the same. The arithmetic body still pushes a real frame and invokes the ordinary return path.

#### Browser interpreter after integration

| Row | Original total | Current total | Loop | Callee and call | Name and receiver | Inputs and frame | Destination | Other |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| arithmetic | 1419 | 1134 | 163 | 423 | 90 | 68 | 163 | 227 |
| callback | 720 | 544 | 163 | 180 | 0 | 38 | 163 | 0 |
| capture | 1205 | 524 | 163 | 173 | 61 | 0 | 127 | 0 |
| consecutive-six | 1017 | 517 | 163 | 0 | 227 | 0 | 127 | 0 |
| consecutive-three | 878 | 516 | 163 | 0 | 227 | 0 | 127 | -1 |
| const-arrow | 802 | 579 | 163 | 173 | 116 | 0 | 127 | 0 |
| const-expr | 816 | 579 | 163 | 173 | 116 | 0 | 127 | 0 |
| declare | 787 | 517 | 163 | 0 | 227 | 0 | 127 | 0 |
| default-hit | 1816 | 517 | 163 | 0 | 227 | 0 | 127 | 0 |
| default-used | 1775 | 548 | 163 | 0 | 227 | 0 | 127 | 31 |
| discard | 562 | 372 | 163 | 0 | 209 | 0 | 0 | 0 |
| empty | 189 | 163 | 163 | 0 | 0 | 0 | 0 | 0 |
| extra | 879 | 650 | 163 | 180 | 90 | 54 | 163 | 0 |
| few | 774 | 507 | 163 | 0 | 219 | 0 | 125 | 0 |
| local-callback | 524 | 413 | 163 | 180 | 0 | 70 | 0 | 0 |
| local-const | 620 | 466 | 163 | 155 | 116 | 32 | 0 | 0 |
| local-control | 235 | 210 | 163 | 0 | 0 | 47 | 0 | 0 |
| local-declare | 591 | 404 | 163 | 0 | 209 | 32 | 0 | 0 |
| local-own | 691 | 515 | 163 | 155 | 165 | 32 | 0 | 0 |
| local-proto | 709 | 538 | 163 | 155 | 188 | 32 | 0 | 0 |
| nested-plain | 1845 | 1383 | 163 | 423 | 299 | 108 | 163 | 227 |
| own | 887 | 628 | 163 | 173 | 165 | 0 | 127 | 0 |
| proto | 905 | 651 | 163 | 173 | 188 | 0 | 127 | 0 |
| rest | 2706 | 684 | 163 | 183 | 90 | 54 | 163 | 31 |
| six | 1017 | 662 | 163 | 180 | 90 | 66 | 163 | 0 |
| store | 339 | 316 | 163 | 0 | 0 | 38 | 0 | 115 |
| this | 1417 | 738 | 163 | 177 | 230 | 0 | 168 | 0 |
| three | 879 | 650 | 163 | 180 | 90 | 54 | 163 | 0 |
| top-declare | 1386 | 1072 | 94 | 180 | 328 | 32 | 126 | 312 |
| top-empty | 697 | 663 | 94 | 0 | 154 | 0 | 47 | 368 |
| top-store | 1030 | 788 | 94 | 0 | 224 | 32 | 126 | 312 |
| top-unit | 1386 | 1072 | 94 | 180 | 328 | 32 | 126 | 312 |
| zero | 1229 | 613 | 163 | 166 | 90 | 0 | 163 | 31 |

The six helper leaves identified in the embedding profile have the following exclusive instruction counts in the merged interpreter. The table counts the named symbol only. A zero can mean that equivalent work moved into a bytecode handler. In a projected declaration there is no callee window or argument vector at all.

| Row | fs_tier0_pop | fs_tier0_push | fs_tier0_init | fs_tier0_call_vector | fs_tier0_read_slot | fs_call_scalar |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| declare | 0 | 0 | 0 | 0 | 0 | 0 |
| capture | 0 | 0 | 0 | 0 | 0 | 0 |
| callback | 0 | 0 | 0 | 0 | 0 | 0 |
| own | 0 | 0 | 0 | 0 | 0 | 0 |
| six | 0 | 0 | 0 | 0 | 0 | 0 |
| rest | 0 | 0 | 0 | 0 | 0 | 0 |
| default-hit | 0 | 0 | 0 | 0 | 0 | 0 |
| arithmetic | 22 | 46 | 0 | 0 | 0 | 0 |
| nested-plain | 30 | 46 | 0 | 0 | 0 | 0 |
| rng | 38 | 46 | 0 | 0 | 0 | 0 |

The native counter attributes inlined guards, allocations and numeric operations to the containing guest function. A method hit uses the original 32-byte property cell. A same-unit prediction tests the current Function, its code, flags and realm, the depth budget for a projected return, and the receiver convention. A guarded projected body has no activation to unwind. A generic callback may enter the actual target through the unit scalar entry or a bridge. Reads and writes of a global each check their live record. The destination reference is resolved before evaluating the right-hand side. An accessor, rebinding, retirement or realm switch therefore takes effect in JS evaluation order.

| Row | Original total | Current total | Largest symbol counts | Other |
| --- | ---: | ---: | ---: | ---: |
| arithmetic | 243 | 192 | gMeasured-1 161, fs_box_number 31 | 0 |
| callback | 252 | 165 | gMeasured-1 147, trivial-1 18 | 0 |
| capture | 255 | 171 | gMeasured-1 153, trivial-1 18 | 0 |
| consecutive-six | 259 | 229 | fs_call_wide 108, gMeasured-1 103, sixth-1 18 | 0 |
| consecutive-three | 169 | 109 | gMeasured-1 110, fs_dynamic_run -1 | 0 |
| const-arrow | 298 | 164 | gMeasured-1 164 | 0 |
| const-expr | 298 | 164 | gMeasured-1 164 | 0 |
| declare | 212 | 131 | gMeasured-1 131 | 0 |
| default-hit | 209 | 139 | gMeasured-1 139 | 0 |
| default-used | 170 | 118 | gMeasured-1 118 | 0 |
| discard | 133 | 91 | gMeasured-1 91 | 0 |
| empty | 28 | 28 | gMeasured-1 28 | 0 |
| extra | 278 | 129 | gMeasured-1 129 | 0 |
| few | 206 | 114 | gMeasured-1 114 | 0 |
| local-callback | 180 | 124 | gMeasured-1 106, trivial-1 18 | 0 |
| local-const | 230 | 126 | gMeasured-1 126 | 0 |
| local-control | 65 | 48 | gMeasured-1 48 | 0 |
| local-declare | 133 | 93 | gMeasured-1 93 | 0 |
| local-own | 269 | 133 | gMeasured-1 133 | 0 |
| local-proto | 285 | 154 | gMeasured-1 154 | 0 |
| nested-plain | 349 | 296 | gMeasured-1 144, plus-1 93, fs_box_number 31, fs_local_direct_agnostic_target 28 | 0 |
| own | 339 | 173 | gMeasured-1 173 | 0 |
| proto | 355 | 194 | gMeasured-1 194 | 0 |
| rest | 753 | 158 | gMeasured-1 158 | 0 |
| six | 475 | 288 | gMeasured-1 162, fs_call_wide 108, sixth-1 18 | 0 |
| store | 138 | 87 | gMeasured-1 87 | 0 |
| this | 292 | 194 | gMeasured-1 194 | 0 |
| three | 278 | 129 | gMeasured-1 129 | 0 |
| top-declare | 431 | 306 | init 257, less_than 31, trivial-1 18 | 0 |
| top-empty | 210 | 159 | init 128, less_than 31 | 0 |
| top-store | 299 | 216 | init 185, less_than 31 | 0 |
| top-unit | 375 | 255 | init 224, less_than 31 | 0 |
| zero | 169 | 114 | gMeasured-1 114 | 0 |

### Epoch and realm costs

Each entry is the change in retired instructions per iteration with Wasmtime epoch interruption enabled, using the same warmed linked units. Wasmtime instruments function entry and loops. The callee projection removes a physical entry while preserving the JS depth limit. An epoch-enabled runtime can still interrupt the caller loop. The ordinary multiple-realm call tests the active realm tag and falls back before changing realm state. A projected call pays the same tag check in the child and the Script runtime.

| Runtime | Tier | Empty | Declare | Capture | Callback | Own | Prototype | Six | Arithmetic | Nested |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| child | native | +17 | +35 | +60 | +60 | +37 | +37 | +63 | +73 | +78 |
| child | inf | +12 | +40 | +46 | +48 | +52 | +51 | +58 | +202 | +215 |
| script | native | +17 | +35 | +60 | +60 | +37 | +37 | +63 | +73 | +78 |
| script | inf | +12 | +40 | +46 | +48 | +52 | +51 | +58 | +202 | +215 |

### Fixed runtime and site memory

| Runtime | Artifact (bytes) | Integration | Merged query parent | Call candidate |
| --- | ---: | ---: | ---: | ---: |
| browser | wasm | 2,169,089 | 2,175,415 | 2,177,018 |
| browser | cwasm | 15,081,480 | 15,137,552 | 15,150,488 |
| script | wasm | 2,302,407 | — | 2,310,179 |
| script | cwasm | 16,129,440 | — | 16,198,360 |

Call site storage remains 12 bytes including its existing four-byte feedback word. A borrowed local callee can add one three-byte prefix. Repeated arguments may use one six-byte prefix in place of multiple load/store pairs. Function records remain 36 bytes. Global reference quickening overwrites the existing operand and site bytes. The method proof reads the same 32-byte property site used by the interpreter. It introduces four transient Wasm locals shared across at most eight inlined calls in a function. Runtime root capacity stays bounded at 65,536 registers per Store. Popping clears the range; unit teardown already releases binding roots and code. Native loop helpers add code per selected name in the unit and reuse its existing GC global. Each linked unit specializes at most eight binding names. Deferred read-only batches keep the shared reader. Sizes are for the page-policy runtime with feedback recording available. Resident bytes depend on pages touched.


### Promotion boundary and compatibility

The page-policy driver uses a real Browser child and a worker threshold of 10,000. Before its explicit checkpoint the million-iteration declaration took 515 instructions/iteration and recorded 1,000,001 logical interpreter entries. The compiler queued two requests; one installed at the checkpoint, taking 0.173 ms to install. The next turn took 131 instructions/iteration and recorded zero interpreter entries. The matched stores took 316 before the checkpoint and 116 after. Under an infinite threshold the declaration stayed at 515 across turns and no request was made. The pending-promotion fixture also exercises a receiver-capturing arrow while feedback is active.

An interpreter-only CPU profile of the documented nested page workload attributed 475 ms to `shimWork`, 770 ms to `pageWork` and 1,651 ms to `pageMain` at their correct source locations. Their helper samples contributed 208, 389 and 774 ms respectively. There were 24 ms in an interpreter frame without a source label.

The call fixtures exercise changing declarations and methods, callback closures sharing code with different environments, bound and proxied callees, class invocation errors, supplied and missing arguments, defaults, rest, receiver-sensitive functions, throws, finally and recursion. Existing runtime tests cover execution in another realm, suspended activations and stack attribution. The canonical JS expectations were generated with Node. The JS regression pass returned 921/921. Three library assertions initially caught extra helpers in deferred loops. Bounding specialization and keeping the original read-only policy fixed all three. The revised code passed 719 library tests, 29 CLI tests, and both encoded interpreter corpora (1,842 cases per threshold). At threshold 2 there were 133,040 interpreted entries and 9,962 compilations. At infinity there were 26,871,485 entries and zero compilations. The agent check passed.

All 64 argument controls improved in each tier. The 21 property/callback controls have two interpreted increases: `brand-key-only` and `brand-public` each gained nine instructions on a callback returning a capture or one of its fields. The other 19 interpreted controls improved. All native property/callback rows were level to the displayed instruction or improved. The application table gives the largest remaining application increases under both comparison baselines.

### Zoo gate

The full gate used `cand-007d62a1-ferroscript`, 11 alternating timed samples and nine interleaved compiles per program. The comparison with the own-query parent uses SHA-256 of the emitted modules in the two independent gate records. Every emitted Zoo module was byte-identical between the query merge and the call-cost branch.

| Workload | Score, integration → call | Instructions | Compile CPU | Wasm bytes |
| --- | ---: | ---: | ---: | ---: |
| raytrace | 5,964 → 6,032 (+1.1%) | +0.01% | +0.51% | +0.26% |
| richards | 3,058 → 2,916 (-4.6%) | +0.00% | -0.77% | +0.27% |
| navier-stokes | 6,528 → 6,679 (+2.3%) | +0.00% | +0.05% | +0.27% |
| deltablue | 3,101 → 2,883 (-7.0%) | +0.12% | +0.72% | +0.26% |
| splay | 4,372 → 4,097 (-6.3%) | -0.17% | +3.22% | +0.37% |
| crypto | 2,947 → 2,958 (+0.4%) | -0.02% | -0.33% | +0.25% |

The two score failures exceed the 5% budget. Both modules have different hashes from the requested `007d62a1` reference. To isolate timing, a separate run compiled those two Zoo sources with the gate's compiler, checked the module hashes, warmed private caches and alternated the binaries for 11 further pairs on CPUs 2 and 3. DeltaBlue's best scores were 2,784 → 2,801 (+0.6%) and Splay's were 4,409 → 4,458 (+1.1%). The median changes were +8.9% and +3.0%. The slower scores did not repeat. The full gate still recorded two failures, outside the specified single-score exception.

## Integration with frame-register locals and enumerated own queries

The interpreter reserves the full callee register window before copying the supplied formal parameters. A scope-free body with lexical locals executes EnterFrame to mark their temporal dead zone. The ordinary body initializes each local. A call may skip that window only after matching an exact return sequence that contains no frame entry, declaration or receiver initialization. Method receivers kept in frame registers retain their TDZ read at the reference. Argument evaluation can borrow a callee or operand only across subsequent inert operands.

The interpreter has 256 single-byte instruction codes. Four certified leaf bodies begin with the same cached binding read. They now share one marker, and the instruction following the read identifies a return, element read, descriptor or creation. General dispatch still executes the cached read. The three freed codes hold the local callee probe, global data read and load before comparison. The remaining call instructions follow the three own-query codes. Manifest version 19 prevents loading a version-18 runtime when those three byte values had different meanings. Every interpreted entry, including a projected return, polls the host-owned promotion queue at the same 256-entry interval when that scheduler is selected. The changes add zero bytes per frame, call site or function record.

Each cell gives promoted / tier 0 instructions per iteration including the driver. Both revisions used the same call fixture. The child runs in a linked Browser realm.

| Operation | Child before | Child merged | Script before | Script merged |
| --- | ---: | ---: | ---: | ---: |
| arithmetic | 192 / 1134 | 192 / 1159 | 192 / 1130 | 192 / 1155 |
| callback | 165 / 544 | 165 / 550 | 165 / 540 | 165 / 546 |
| capture | 171 / 524 | 171 / 537 | 171 / 524 | 171 / 537 |
| consecutive-six | 229 / 517 | 229 / 535 | 229 / 517 | 229 / 535 |
| consecutive-three | 110 / 517 | 110 / 535 | 110 / 517 | 110 / 535 |
| const-arrow | 164 / 579 | 164 / 593 | 164 / 579 | 164 / 593 |
| const-expr | 164 / 579 | 164 / 593 | 164 / 579 | 164 / 593 |
| declare | 131 / 517 | 131 / 535 | 131 / 517 | 131 / 535 |
| default-hit | 139 / 517 | 139 / 535 | 139 / 517 | 139 / 535 |
| default-used | 118 / 548 | 118 / 565 | 118 / 548 | 118 / 565 |
| discard | 91 / 372 | 91 / 388 | 91 / 372 | 91 / 388 |
| empty | 28 / 163 | 28 / 164 | 28 / 163 | 28 / 164 |
| extra | 129 / 650 | 129 / 657 | 129 / 646 | 129 / 653 |
| few | 114 / 507 | 114 / 527 | 114 / 507 | 114 / 527 |
| local-callback | 124 / 413 | 124 / 419 | 124 / 409 | 124 / 415 |
| local-const | 126 / 466 | 126 / 478 | 126 / 466 | 126 / 478 |
| local-control | 48 / 210 | 48 / 211 | 48 / 210 | 48 / 211 |
| local-declare | 93 / 404 | 93 / 420 | 93 / 404 | 93 / 420 |
| local-own | 133 / 515 | 133 / 530 | 133 / 515 | 133 / 530 |
| local-proto | 154 / 538 | 154 / 552 | 154 / 538 | 154 / 552 |
| nested-plain | 296 / 1383 | 296 / 1423 | 296 / 1379 | 296 / 1419 |
| own | 173 / 628 | 173 / 645 | 173 / 628 | 173 / 645 |
| proto | 194 / 651 | 194 / 667 | 194 / 651 | 194 / 667 |
| rest | 158 / 684 | 158 / 690 | 158 / 680 | 158 / 686 |
| six | 288 / 662 | 288 / 669 | 288 / 658 | 288 / 665 |
| store | 87 / 316 | 87 / 317 | 87 / 316 | 87 / 317 |
| this | 194 / 738 | 194 / 747 | 194 / 734 | 194 / 743 |
| three | 129 / 650 | 129 / 657 | 129 / 646 | 129 / 653 |
| top-declare | 306 / 1213 | 306 / 1224 | 306 / 1209 | 306 / 1220 |
| top-empty | 159 / 664 | 159 / 667 | 159 / 664 | 159 / 667 |
| top-store | 216 / 929 | 216 / 933 | 216 / 929 | 216 / 933 |
| top-unit | 256 / 1213 | 256 / 1224 | 256 / 1209 | 256 / 1220 |
| zero | 114 / 613 | 114 / 620 | 114 / 609 | 114 / 616 |

### Own queries and factory costs on the two heads

Each pair gives promoted / tier 0 instructions. The query rows include the driver so the effect of projecting the control callback is visible. The final guard over its own control measured 458 / 1,873.

| Query, including driver | Query head | Call head |
| --- | ---: | ---: |
| compact/hit/constant/control | 536 / 1,719 | 536 / 882 |
| compact/hit/constant/static | 723 / 2,288 | 723 / 2,089 |
| compact/miss/variable/static | 742 / 2,425 | 742 / 2,226 |
| compact/hit/variable/capturedCall | 854 / 2,627 | 854 / 2,380 |
| dict/hit/variable/static | 901 / 2,367 | 901 / 2,168 |
| dict/miss/variable/static | 861 / 2,394 | 861 / 2,195 |
| array/miss/constant/descriptor | 1,127 / 2,819 | 1,127 / 2,399 |
| function/miss/constant/descriptor | 1,252 / 3,039 | 1,252 / 2,618 |
| embedder/control | 561 / 1,500 | 570 / 838 |
| embedder/descriptor | 995 / 2,871 | 1,004 / 2,622 |
| embedder/check | 1,019 / 2,911 | 1,028 / 2,711 |

| JSX workload over its control | Enumeration integration | Query head | Call head |
| --- | ---: | ---: | ---: |
| factory-10 | 9,855 / 21,553 | 7,298 / 19,609 | 7,298 / 19,586 |
| redux-10 | 9,802 / 20,921 | 7,250 / 18,765 | 7,250 / 18,707 |
| update-5 | 1,563 / 4,720 | 1,666 / 4,767 | 1,666 / 4,632 |
| changed-5 | 2,841 / 7,688 | 2,944 / 7,865 | 2,944 / 7,491 |

For four enumerated keys the final loop control consumed 1,075 / 5,913 instructions and the loop with the captured own check consumed 2,018 / 8,081. The incremental cost per key was 236 / 542.

The JSX columns above used different initial GC heap sizes. Replaying the query binary with the enumeration benchmark’s 8 MiB heap puts the promoted class prefix back at 242 instructions. The 1 MiB retirement configuration collects during the timed batch. The matched-heap figures and individual reads are in [the JSX measurements](jsx-loops.md#class-update-retest-with-matched-heaps).

Across 182 promoted query rows, the absolute change between the two merged heads ranged from +0 to +9 instructions per iteration, driver included.

Across 182 interpreted query rows, the absolute change between the two merged heads ranged from -525 to -116 instructions per iteration, driver included.

Escaping data and accessor descriptors still occupied 80 bytes each in both tiers.

Moving the scheduling-mode read inside the 256-entry test saved five tier-zero instructions on a top-level declaration and seven on a captured call compared with the initial merge. The promoted call rows matched the previous call branch to the nearest instruction. Interpreted captured calls went from 524 to 537, rest calls from 684 to 690 and nested calls from 1,383 to 1,423 across the integration. The checkpoint reorder also reduced the interpreted React factory from 19,757 to 19,586 over control. The eight own checks accounted for 2,179 promoted instructions in the full-minus-no-own reduction, previously 5,030.

The query head passed 922 JavaScript regressions, 722 library tests, 29 CLI tests and all 1,844 encoded corpus cases at each threshold. The call head passed 722 library tests, 29 CLI tests and all 1,852 encoded cases at each threshold. At threshold 2 the latter recorded 133,154 interpreted entries and 9,998 compilations. With promotion disabled it recorded 26,872,543 entries. Both heads passed all 54 Zoo gate comparisons on the first run against cand-e3c04d30-ferroscript. The Wasmtime 50.0.0 archive reproduced all 254 pristine files and all 268 files after patching, including 76 recorded patched-file hashes. Applying the JAWSM changes to the integration vendor tree reproduced each branch's vendor tree.
