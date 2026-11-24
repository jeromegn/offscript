# On-stack replacement for tier-0 loops: scope and decision (2026-11-24)

Not built. This note records what the missing piece costs, what it would take
in this engine, and why the sprint that asked for it stopped at a design.
`docs/page-tiers.md` ("Leaving tier 0 during a turn") has the earlier
tail-transfer prototype and `docs/visit-tiers.md` the census that deferred it.

## What a single activation costs today

A function entered once that then loops for a long time stays interpreted to
the end: a back-edge only records heat (`fs_tier0_backedge`), the compile is
requested from it, and published code is picked up by the next *entry*.

`once(n)`: `let s = 0; for (let i = 0; i < n; i++) s += (i & 7) * 3;`, called
once with three million iterations, CLI at `8d8d3f05` plus this branch,
`perf stat -e instructions:u`, minus the same script with zero iterations:

| Policy | Instructions per iteration |
| --- | ---: |
| `FERROSCRIPT_TIER_THRESHOLD=1000` (a tiered script, as Bowser's first visit) | 785 |
| `FERROSCRIPT_TIER_THRESHOLD=inf` with `--lazy` (interpreter only) | 784 |
| `--lazy` (the CLI's default lazy policy) | 30 |
| `FERROSCRIPT_TIER_THRESHOLD=0` with `--lazy` (eager native) | 30 |

So the loop pays 26 times the native cost for as long as the activation
lasts, and the promoted code this run compiles is never entered.

## How much of a page that is

- Bowser's repeat visits run classic scripts from the whole-script precompile
  and modules from the module cache, with no tier 0. On-stack replacement can
  only help a first visit, a script that is not cached, and dynamic code.
- `docs/visit-tiers.md` sampled four application workloads: frames still
  interpreting after their own batch was published were 0, 0, 11 and 0 of
  520 to 792 samples (at most 2.1%); functions with a call-free loop were 0
  to 71 samples on the first visit and 0 on the second.
- The Speedometer audit of 2026-11-22 (`engrun`, item 7) put `Tier0_loop` at
  12.3% of first-iteration instructions on twelve suites and 0.7% in
  iterations 4 and 5, and estimated on-stack replacement at 0.1 to 0.15% in
  steady state and 0.5 to 1% of a first iteration. Most first-iteration tier-0
  time is many short activations before their batch lands, which replacement
  does not touch. The one named single activation,
  `findOptimalSegmentation` on Perf-Dashboard, was measured before Bowser
  compiled repeat-loaded scripts with the optimizing compiler.

## What it would take here

Tier 1 is not a second code generator over the bytecode. A promoted function
is compiled from JavaScript source through the same lowering as an eager
script, with its own Wasm locals, scope elision and numeric representations.
There is no map from a bytecode offset to a point in that code, and Wasm
cannot enter a function in the middle. Replacement therefore needs a second
compiled entity per loop: a continuation that takes the live registers as
parameters and starts at the loop header. That requires, each with its own
failure modes:

1. **A loop the emitter can describe.** A `for`, `while` or `do` statement
   directly in the function body (not inside `try`, `switch`, a labelled
   block, `with` or another loop), in a function that is not a generator,
   async function, class constructor or derived constructor, uses no
   `arguments`, `eval`, `new.target` or `super`, and whose locals are all in
   registers (none captured). Expression temporaries are dead at such a loop
   header; `for-in` and `for-of` keep iterator state in temporaries and are
   out.
2. **A continuation compiled from source.** Its text has to keep every
   source position (stack traces, `Function.prototype.toString` of inner
   functions, call-feedback and parameter-feedback spans), the strictness
   directive, TDZ and `const` semantics of the locals it receives, labels on
   the loop, and hoisted `var` and function declarations that follow it.
3. **A request and a publication.** The continuation is a new kind of entry
   in the batch protocol (`take_tier_up_requests`, `install_tier_up`, the
   managed workers), in the tier-up cache and its digests, in
   `TierUpHistory` replay, and in unit retirement
   (`docs/realm-retention.md`).
4. **A poll on the back-edge.** Published code is linked only on the Store
   thread at a host crossing, and back-edges deliberately have none
   (`docs/tier0-background-tierup.md`). The prototype's poll every 4,096
   back-edges cost 287 → 298 instructions per iteration on a loop that never
   transfers.
5. **The transfer.** Read the register window, call the continuation with
   the frame's receiver and scope, return its result from the interpreter
   frame, keep the call budget, the source stack and the realm consistent,
   and leave the register window to its owner. An exception from the
   continuation must look like one from the original frame.

The prototype in `docs/page-tiers.md` did step 5 for one hand-written
two-register loop (1,054 → 367 instructions per iteration including the
install). Steps 1 to 4 are new compiler, protocol and cache work in four
subsystems, each of which has needed review rounds for smaller changes
(`docs/script-call-feedback.md`, `docs/speculative-leaf-inlining.md`).

A cheaper variant was considered: synthesize the continuation as a
`Function`-constructor unit at the transfer point and compile it on the page
thread. It avoids the batch protocol but puts 8 to 17 ms of compilation
(`docs/page-tiers.md`, "Cost to amortize") into the turn that is already
slow, and still needs steps 1, 2 and 5.

## Decision

The measured ceiling is a first-visit effect of at most about 2% on the
workloads sampled so far (2.1% of samples on one of four, none on the other
three; the Speedometer audit inferred 0.5 to 1% of a first iteration),
against a change that adds a second compiled form of a function and a host
crossing on back-edges. It was not built in this
sprint. What would change the decision: a first-visit trace of a real page
where one activation's loop is a visible share of load time (the sampler of
`docs/visit-tiers.md` gives "active after own installation" directly), in
which case steps 1 and 2 restricted to counted `for` loops over register
locals are the place to start.

## Dynamic code

`eval`, indirect `eval` and the `Function` constructors already start in
tier 0 by default since 2026-11-09 (`docs/eval-tier0-policy.md`); they are
promoted on the workers at 1,000 heat ticks like any other function. Checked
on this branch with `FERROSCRIPT_TIER_STATS=1`: an indirect `eval` of a
program with closures, loops and `try`, and a `new Function` body, report
"4 interpreted bodies" and "2 interpreted bodies" with no native helpers;
`FERROSCRIPT_EVAL_TIER0=0` compiles them natively instead. Bowser's own
measurement after that change records the three botguard `eval` requests of
a YouTube document with no synchronous native compile
(`docs/tier0-compiler-worker.md` in Bowser). The remaining native fallbacks
are the shapes the emitter in `tier0.rs` rejects (`Emitter::unsupported`),
which is a coverage question for the interpreter, not a routing one.
