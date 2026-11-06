# Below-threshold native work follow-ups

Branch: `agent/lazy-emit`, base `512245dd`. First fix: `ebb01115`.

## Contextual computed method keys

Direct lazy eligibility inspected a method's parameters/body, while first-call
range emission reparsed its creation key too. Generator `yield` keys passed
eligibility, failed that parse and compiled natively even at infinity.

Preparation now checks computed keys for contextual syntax (`yield`, `await`,
`super`, `new.target`, private names). These methods retain eager bytecode,
original creators, Scope layouts, source text and reflection. Ordinary methods
retain lazy emission. The guard covers class/object methods and associates the
key with the exact function span, including when a key contains functions.

The scan borrows the AST and allocates nothing; it runs only for computed keys.
No retained metadata/cache is added. Cold contextual methods pay bytecode
emission up front; called methods avoid a failed parse and native compiler
entry. At infinity the existing computed-suspension fixture now has **zero**
heat promotions (previously four per compiler setting), contexts and native
bodies. At threshold 2 its seven hot methods still promote.

## Resource scopes

Synchronous `using` bindings now execute in bytecode in blocks, function bodies
and traditional for-heads. The for-head stack lasts for the entire loop; body
stacks last for each iteration. Const/TDZ cells retain the existing Scope ABI.

Three bytecodes create the hidden resource stack, register a value through
`fs_add_disposable_resource`, and dispose through `fs_dispose_resources`.
Existing handlers preserve the stack below their temporary-clear boundary.
Normal exits, return, break, continue and generator return dispose exactly once;
throw paths use the helper's existing SuppressedError chaining. Registration
precedes binding initialization. Ordinary block emission now shares the same
cleanup-aware block implementation as try/finally.

Scopes without resources emit no additional runtime instructions or allocations.
Preparation adds one allocation-free scan of their immediate declarations.
Resource scopes allocate the same hidden record/linked entries as native
lowering and reserve four temporary registers (stack plus handler). Disposal
clears resource links before invoking callbacks; normal completion clears the
stack register and all three handler registers. Exceptions use existing frame
unwinding. No new queue/cache or long-lived root is introduced. Runtime fixed
code grows by three dispatch handlers; no isolated size/RSS claim is made.

`using-in-for-head.js` now has **zero native preparation contexts** at infinity
and 2, in both compiler settings. Its unsupported `await using` function still
compiles as one native-only body on first call. This replaces the whole-script
native context; it does not claim universal resource bytecode coverage.
Async resource scopes and for-of resource bindings retain the general native
fallback. Deferred range eligibility still rejects resource declarations, so
newly supported synchronous owners receive eager bytecode rather than risking
first-call native emission. Final tiered unit cache identity: v66.

The new `tier0-using-cleanup.js` covers disposal ordering, pending return values,
SuppressedError chains, loop exits, switch blocks, generator return and escaping
closures. Independent-corpus assertions forbid preparation contexts for both
resource fixtures and forbid all infinity native compilations for the new one.

## Validation

Logs: `target/lazy-followups/` (uncommitted).

- Full library: 349 passed, zero failed, 19 ignored.
- Full independent corpus, encode checked, infinity and 2: 780 cases each,
  zero regressions or inherited failures. Infinity's heat-promotion assertion
  passes throughout.
- Filtered linked corpus (`class,using,tier0-direct`), encode checked, infinity
  and 2: 74 cases each, zero failures. Counts: 5,087 interpreter entries / four
  allowed native compilations at infinity; 1,056 entries / 390 compilations at 2.
- Focused independent resource fixtures pass at both thresholds/settings; the
  synchronous fixture has zero native compilations at infinity.
- Ordinary js_regressions for the computed-key and two resource fixtures:
  six variants pass across default/unoptimized compilers.
- Test262 `language/statements/using`, threshold 2: 154/154 variants pass both
  with and without optional optimization passes.
- `scripts/agents.py check --path .` and `git diff --check` pass.

No checkpoint performance gates or page measurements were run in this session.
Expected benefit is removal of the measured below-threshold native work; no
runtime speed or resident-memory improvement is claimed from these counters.

## Integration and next step

Lane-check Test262 selections: `language/expressions/class`,
`language/expressions/object`, `language/statements/using`,
`language/statements/for`.

Remaining costs: eager bytecode for contextual keys/resources; native-only
async resource owners; bounded first-call parsing for other deferred bodies.
Extend async resource bytecode only with exact disposal/await ordering tests;
then consider parsing computed method bodies without their creation keys.
