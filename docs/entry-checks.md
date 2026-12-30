# Cheap entries for runtime helpers

A Next.js page calls runtime functions about 87,000 times per request. Most
answer from a cache within a few instructions, so what every call pays before
and after its own work matters: the epoch check, the stack-limit check, saved
registers, and moves around calls that rarely run. The Wasmtime fork removes
most of that. `Config::offscript_light_entries(true)`, which `src/host.rs` sets,
turns on the changes to the checks and to callee-saved registers. The two about
rare and cold calls apply to every module.

| Cost | What changes | Off switch |
| --- | --- | --- |
| Epoch check on entry | Omitted by functions without loops that run a bounded number of operators before the next check. | `OFFSCRIPT_BOUNDED_ENTRY=0` |
| Stack-limit check | One `cmp [limit], rsp` for frames under 1 KiB. Omitted by functions with small frames when only a bounded number of unchecked frames can be live. | `OFFSCRIPT_BOUNDED_STACK=0` |
| Values live across a rare call | Blocks with calls count as cold if the function can return without any call (`rare_calls.rs`). | `OFFSCRIPT_RARE_CALLS=0` |
| Arguments and results of cold calls | A call in a cold block no longer constrains the register allocator. | `OFFSCRIPT_COLD_PRESERVE_ALL=0` |
| Callee-saved registers | A function whose calls are all cold or tail calls is also allocated without them, and the cheaper result is kept. | `OFFSCRIPT_LEAF_REGS=0` |

The switches are for measurement. They apply when code is compiled, and
artifact caches do not key on them, so use a fresh cache directory.

## Why it is safe

- **Interruption.** `wasmtime_environ::bounded_entry_functions` bounds the
  operators between two epoch checks. Recursion always meets a check: inside a
  module the call that closes a cycle fails the analysis, and a cycle through
  unknown callees passes an escaping function, which either checks or returns
  without another unknown call. The host can call such a short export after the
  deadline without a trap; anything the export calls that can run longer still
  checks.
- **Stack overflow.** Wasm can use up to 9 KiB beyond `max_wasm_stack`: 1 KiB
  for a frame that compares `rsp` alone, the rest for unchecked frames.
  `bounded_stack_functions` bounds how many of those can be live above the last
  checked one, and the code generator only drops the check for frames up to 256
  bytes. An escaping function may leave only by tail calls, so a cycle between
  modules does not grow the stack between checks. Inlining a function that
  checks makes its caller check. An embedder's threads need that much stack
  beyond the limit; ours have it.
- **Garbage collection.** References live across a collecting call are still in
  stack-map slots, whether or not the call is cold.

Tests: `bounded*` in `crates/environ/src/non_collecting.rs`,
`tests/epoch_inlining.rs`, `rare_calls.rs`, and
`cranelift/filetests/filetests/runtests/offscript-cold-calls.clif` (which also
covers the leaf register pass), all in the Wasmtime fork.

## Measured

Zen 4, one worker, 16 connections, instructions per request. Each row compares
two consecutive builds that differ only in that step.

| Step | Next HTML | Next JSON | Nuxt HTML | Nuxt JSON |
| --- | --- | --- | --- | --- |
| Stack-limit checks | -1.1% | -1.7% | -1.6% | -1.4% |
| Rare calls and leaf registers | -1.0% | -0.4% | -0.7% | -0.8% |
| Unconstrained cold calls | -1.9% | -2.0% | -1.4% | -1.4% |

Cycles move much less (0 to -1.7%): most of the removed instructions are
pushes, pops and moves that Zen 4 renames or executes in parallel. Next HTML
waits for instruction fetch instead (see [code placement](code-placement.md)).
Unconstrained cold calls grow the runtime's native code by 2.2%, because each
cold call now carries its own moves.
