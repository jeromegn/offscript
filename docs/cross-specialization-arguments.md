# Direct calls with unmapped arguments

The scalar and vector entries for a JS function can share facts about the incoming call. In particular, the caller already passes an exact argument count, and an unmapped arguments object uses the current realm's poison accessor for `callee`. Neither fact requires reading the active closure.

## Eligibility and call budget

On the existing lazy arguments path, whole-program compilation of an unmapped site now passes the poison function directly to `fs_arguments_snapshot`. The ordinary factory continues to select the current closure for a mapped object. The shared snapshot helper preserves the actual argument values and the realm of the accessor even if the result escapes.

A strict tail call with more than four operands can reach a function's own vector entry from its specialized scalar entry. The effect graph keeps this edge. The budget analysis accepts the transfer as a self tail call only when there is no ordinary direct call to that entry from the same body. A marked scalar body restores its budget before the tail call and the vector entry takes one level on entry. Independent vector bodies must still pass the full observer and budget checks, and other callers still disqualify direct entry.

This makes whole-program guarded direct calls possible for functions that branch on argument count and use `arguments` conditionally. The dispatch guard still checks function code, realm and strictness and passes the actual closure's scope. A replacement, an observer such as a direct eval caller, and an incompatible receiver keep the existing call protocol.

## Carrying the actuals through the callee

* Compare the incoming count directly to a pooled nonnegative integer literal while the arguments object is fresh. The scalar entry uses the caller's i32 count and the vector entry uses its actual array length. Branches can consume an i32. Value uses retain a JS boolean.
* For an ordinary `slice.call(arguments, start)` with a constant nonnegative integer, use the existing guard for the two evaluated builtin functions, realm and available call budget. A successful guard obtains a fresh array from the caller's slots or argument vector. This avoids constructing the intermediate arguments object and its snapshot. Getters during method lookup still run before the guard.
* After materialization the original length lookup, comparison and call remain live. A changed method receives the real arguments object, and all subsequent references see the same object. The fallback also handles a changed length, index properties and side effects of coercion.

Skipping temporaries requires that each is used only by the matched store and read. The extra use-count scan is limited to whole-program candidates with at most four conditional escapes and at most 600 Wasm instructions before rewriting. It creates no runtime caches or extra function versions.

## Primitive facts in guarded leaf calls

The existing speculative inliner can answer type and nullish tests on a known number, boolean or pooled string argument. It still evaluates the argument expression and executes its bailout checks before using the answer. This avoids constructing a temporary number box just to inspect its type. Unproven types and predicates keep their original checks. The primitive-predicate regression exercises coercion, reassignment and a mix of primitive and object values.

## Checks

The regression `tests/js/cross-specialization-arguments.js` covers changed methods, getters, closure and receiver identity, both entry widths, mutations, arguments descriptors, and strict and sloppy calls. The call-protocol unit test `scalar_to_vector_self_tail_keeps_effects_without_a_second_budget_level` distinguishes tail transfers, ordinary calls and unrelated entries.

In the 12-card unbundled renderer, inspection of generated Wasm shows eight guarded direct calls from the product component to the imported element factory. Previously all eight used the general scalar call path. The factory compares the incoming count with two and three and can copy the trailing children directly. In the combined post-initialization diagnostic, the full scalar call protocol ran 13 times per render, down from 140. The difference matches all 127 element factory invocations. The timing and allocation results include other compiler changes in the same build.
