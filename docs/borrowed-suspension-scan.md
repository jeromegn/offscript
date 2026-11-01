# Borrowed coroutine presence detection

Await/yield detection now reads borrowed instruction lists instead of using
`InstructionsCursor`, whose `next` returns an owned instruction clone. This
ordinary compiler pass runs inside the original compilation visit; there is no
preparation command, feature policy, extra execution or background work.

The old scan copied string-bearing instruction operands and constructed/cloned
structured-arm bookkeeping while proving that a function had no suspension.
The new scan visits the same instructions by reference, short-circuiting on the
same nine exact `Call` markers. It preserves depth-first Block/Loop, If then/else
and Try body/ordered catches/catch-all traversal. CallRef, ReturnCall, raw text,
labels and similar names do not qualify. Read borrows end before any rewriting.
The actual mutating transformer resets its cursor before rewriting, so the
presence check need not select or advance that cursor.

There is no IR/type layout change or new retained cache, descriptor or root.
The presence traversal allocates no instruction/arm vectors, copies no operand
strings and clones no Rc handles. It retains immutable borrow guards only on
the existing recursion stack. The old detector was already Rust-recursive at
48a's `await_keyword_transformer.rs:1973`; the cursor's explicit bookkeeping
did not remove that recursion. A differential test covers depth4096 for both
present and absent markers on the compiler's existing16MiB stack size.

Function-key enumeration, real coroutine rewriting and unconditional
`compact_state_transfers` finalization remain unchanged. Frozen runtime
functions remain excluded by the same `function_keys` enumeration. No scan is
skipped because an async/generator set is empty, and the async/generator
transformer passes themselves are unchanged.

Expected benefit is fewer compilation allocations, copied string bytes and
instruction visits through mutation-cursor machinery. Magnitude is unmeasured.
The current profile's4.19% WatInstruction::clone and1.52% current_instruction
leaf shares span many callers; poor unwind coverage prevents attributing those
shares to this scan. Neither those percentages nor the earlier bundled
coroutine phase timing is a predicted saving. TOTAL instruction comparison,
including the complete original application compilation, remains required.

Focused validation uses the authorized wrapper with filters after `--`:

```
scripts/agent-cargo.sh test --lib -p ferroscript -p jawsm -- suspension_presence
FERROSCRIPT_JS_VARIANTS=default,unoptimized scripts/agent-cargo.sh test --test js_regressions -- generator-catch-continuation generator-conditional-yields generator-loop-suspension async-yield-star async-lexical-locals
```

Four new private scanner tests pass: exact markers/false positives, every
structured arm, observable short-circuiting and deep comparison against the old
cursor detector. The five existing JS fixtures pass in both configurations
(10 cases), covering nested catches, loops, branches, awaited lexical state and
async delegation.

The broader old vendor transformer group has six pre-existing snapshot failures:
removed continuation names and obsolete expected locals/execution-context IR.
An isolated clean48a worktree reproduces the same six failures with identical
normalized diagnostics. The fixtures were not weakened or repaired in this
lane. Raw candidate/baseline logs and the comparison proof are retained under
`/data/ferro-agents/lazy-parity-20261101/await-scan/`.
