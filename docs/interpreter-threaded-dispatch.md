# Threaded dispatch for the interpreter: a model test (2026-11-11)

Question: would one small function per bytecode handler, each tail-calling
the next (`return_call`), with the interpreter state passed as arguments,
beat the one big `fs_tier0_loop` (about 126 instructions and 29 cycles per
dispatch, state reloaded from stack slots at every dispatch)? Model only; no
engine code changed.

## How it was run

`scratchpad/model/gen.py` (and `gen4.py`, `gen4t.py`) generate WAT modules
with the same 160 handlers in each shape; `scratchpad/model/dispatch_model.rs`
(an uncommitted example in the worktree, built with `agent-cargo.sh build
--example`) compiles and runs one under `ferroscript::runtime_config()`, the
engine configuration Ferroscript uses (GC, tail calls, exceptions, the same
optimization level and inlining). Ops are 4 bytes in linear memory
(`[opcode, a, b, 0]`); registers are i31refs in an anyref table, as in the
real loop; handlers are constant, register load, register store, add,
compare-and-skip, and a call to an out-of-line helper (too large to inline)
that holds GC references across the call. Instructions and cycles are
`perf stat` of N iterations minus 1, divided by dispatches; ten alternating
runs, minimum and first quartile; load average 15-28.

- **A**: one function, `loop` + `br_table` on a byte opcode, inside a
  `try_table`, state in locals.
- **B**: one function per handler, `(pc, base, count, acc, scope, this, fn,
  record)`, ending in `return_call_indirect` through a funcref table, or
  `return_call_ref` on a function reference from a GC array.
- **B4**: as B with four state arguments (pc, base, acc, scope); the rest in
  globals, as a frame object would hold them.
- **B4 typed**: B4 with a table of type `(ref $h)` (no signature check).

## The two dispatch sequences

A reproduces the real symptom: its dispatch is the real loop's, pc and the
memory base reloaded from stack slots:

    mov 0x38(%rsp),%rdi; mov %edi,%ecx; mov 0x50(%rsp),%rax
    movzbq (%rax,%rcx,1),%rdx; mov $0xa0,%esi; cmp %esi,%edx; cmovb %edx,%esi
    lea table(%rip),%rdi; movslq (%rdi,%rsi,4),%rdx; add %rdx,%rdi; jmp *%rdi

B's register-load handler (the whole handler, 8 arguments) is 75
instructions: the stack-limit check (5), a frame and five callee-saved
saves and restores, four of the eight arguments loaded from and stored back
to the caller's stack area (Cranelift's Tail convention on x64 passes only
four state arguments in registers after the two vmctx), the work, and the
call: the table bounds check (with a Spectre `cmov`), the lazy-initialization
check of the funcref table (with a cold libcall, which is why the handler
saves callee-saved registers at all), a null check, a signature check, and
`jmp *%r10`. With `return_call_ref` on a GC array every dispatch calls the
host (`get_interned_func_ref`), since the GC heap stores function
references as interned ids. B4 (four arguments) drops the stack traffic
(about 60 instructions); a typed table drops the signature check; the
lazy-initialization check and its callee-saved saves remain.

## Instructions and cycles per dispatch

| Program | A | B, indirect | B, ref | B4, indirect | B4, typed table |
| --- | ---: | ---: | ---: | ---: | ---: |
| simple handlers, 8-op loop | 30.1 ins, 5.6 / 5.6 cyc | 79.5, 24.0 / 24.1 | 364.7, 91.7 / 92.3 | 61.6, 19.7 / 22.7 | 57.6, 18.3 / 20.5 |
| 30% helper calls, 10-op loop | 43.2, 8.4-8.8 | 92.4, 24.9 / 25.0 | 378.8, 95.4 / 95.6 | 76.7, 18.9 / 23.4 | 72.4, 20.1 / 23.4 |
| 4,000 random ops (mispredicting), 30% calls | 42.5, 25.2 / 25.3 | 92.1, 39.8 / 39.9 | 378.4, 125.6 / 125.6 | 76.1, 34.8 / 35.5 | 71.8, 35.4 / 36.2 |

(cycles: minimum / first quartile). A throw caught and resumed costs about
2,800 instructions per exception in both shapes (A: its `try_table` around
the loop; B4: a driver around the first call, re-entering dispatch from state
saved to globals before the throwing call); cycles were too noisy to rank
(about 800 per throw in A, 300-800 in B4).

A helper-calling handler costs A about 44 instructions more than a simple
one, B4 about 50: B saves nothing it would not anyway, but every live state
argument must survive the call in callee-saved registers or the frame, the
same work A does with its slots.

## What this says

Threaded dispatch as Wasmtime compiles it today is 2-3 times slower per
dispatch than the one big function, not faster: every handler pays a
function's fixed costs (stack check, frame, callee-saved registers forced by
the funcref table's cold lazy-initialization path, table bounds and null
checks) that the big loop pays once, and only four state values travel in
registers. So none of the real loop's 29 cycles per dispatch is recoverable
by restructuring alone. It could only become competitive with engine work:
eager (non-lazy) handler tables, no stack-limit check in handlers that only
tail-call (the caller's check covers a frame of fixed size), more Tail-
convention argument registers, and a dispatch that loads a code pointer
without the table checks. Even then the model's big loop dispatches simple
handlers in 5.6 cycles, so the real loop's 29 cycles are mostly its handlers'
own work and helper calls, not dispatch.

Risks of the threaded shape, ranked: (1) per-dispatch function overhead in
Wasmtime (measured above; sinks it today); (2) exceptions: handlers cannot
share one `try`, so a driver must re-enter dispatch from state saved in the
frame, which requires every handler that can throw to write its state back
first; (3) suspension (generators, async) needs the state in a heap frame
anyway, and the stack-trace walk and side array need a per-activation record
that the big loop keeps in its frame; (4) tier-up counters and the
direct-call path move into handlers, which is easy. A hybrid (the dozen
hottest opcodes threaded, falling back to the loop) inherits (1) for those
opcodes, which are exactly the ones where dispatch overhead dominates.

Judgement: no prototype.
