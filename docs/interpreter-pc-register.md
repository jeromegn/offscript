# Interpreter dispatch state in a register: a ceiling (2026-11-11, model)

Question: what would keeping `fs_tier0_loop`'s bytecode position (and the
code base) in a register across dispatch save, compared with the stack slot
regalloc2 gives it today? Measurement only; the real loop was not changed.

## The real loop (profile, `d0d55113`, interpreter-only zoo-richards)

From the LBR profile of docs/runtime-code-classes.md: about 126 executed
instructions per dispatch in all (69 in the loop itself, the rest in the
helpers it calls), about 29 cycles per dispatch (27.3 G instructions, about
6.4 G cycles, about 217 M dispatches). The dispatch block is

    mov 0x158(%rsp),%rdi          ; pc, from its slot
    mov %edi,%ecx
    mov 0x220(%rsp),%r10          ; the code base, from its slot
    movzbq (%r10,%rcx,1),%rdx     ; opcode
    mov $0xbc,%eax; mov %edx,%edx; cmp %eax,%edx; cmovb %edx,%eax
    lea table(%rip),%rdx; movslq (%rdx,%rax,4),%rax; add %rax,%rdx
    jmp *%rdx

Per dispatch the loop loads stack slots 18.7 times and stores 9.3 times:
the pc slot 2.4 loads and 1.1 stores, the code base 3.9 loads, the vmctx
slot 3.3 loads. pc is a loop-carried value that goes through memory on every
dispatch (store in the handler, reload at the next dispatch).

## Model (not the real loop)

A C dispatch loop with the same shape (computed goto over a jump table, pc
advanced by each handler, a byte opcode and an operand, handlers touching a
register table in memory), `scratchpad/model/disp.c` and `disph.c`, gcc -O2,
pinned to one core, 5 runs each, load average 25-30 (cycles: minimum and
median per dispatch). "slot" keeps pc in a volatile stack slot: one store
in each handler, reloads before use, as in the real loop.

| Handler work, program | pc in a register | pc in a stack slot |
| --- | ---: | ---: |
| tiny, 64-op program (predictable) | 19.0 ins, 6.4 / 7.0 cycles | 25.2 ins, 12.7 / 13.3 cycles |
| tiny, 4,096-op program (mispredicting) | 18.9 ins, 26.6 / 27.3 cycles | 25.1 ins, 32.2 / 32.9 cycles |
| about 65 instructions, 64-op program | 65.3 ins, 26.4 / 30.1 cycles | 70.4 ins, 37.0 / 40.1 cycles |
| about 65 instructions, 4,096-op program | 65.1 ins, 40.2 / 43.4 cycles | 70.4 ins, 48.2 / 49.2 cycles |
| about 170 instructions, 64-op program | 167.2 ins, 75.7 / 77.6 cycles | 173.6 ins, 81.2 / 83.2 cycles |
| about 170 instructions, 4,096-op program | 167.3 ins, 76.7 / 79.8 cycles | 173.6 ins, 82.5 / 85.9 cycles |

The slot costs 5.5-10 cycles per dispatch for about 6 extra instructions,
consistently, at every handler size: the loop-carried pc goes through a
store and a forwarded load on every dispatch, and everything the next
handler does starts from it. Unlike prologue traffic, this is on the
critical path.

## Ceiling and what a real round would involve

If the real loop pays what the model pays, pc in a register saves about 5-6
of its about 29 cycles per dispatch: up to 15-20% of interpreter time, more
than any instruction-count change measured so far, with the code base (3.9
reloads per dispatch) on the same chain. The model is not the real loop: its
handlers are simpler, and the real loop's helper calls (57 of the 126
instructions per dispatch) are separate dependency chains.

The real experiment: Cranelift's pinned register (`enable_pinned_reg`, r15
removed from allocation in every function, `get_pinned_reg`/`set_pinned_reg`)
holding fs_tier0_loop's pc local, by translating that one local's
`local.get`/`local.set` in that one function to the pinned-register
instructions; r15 is callee-saved in the host ABI, so libcalls preserve it.
Cost: one register fewer for all generated code (measure that separately),
and the pc must be written back to the frame where error stacks read it.
About a day including measurement.

Stage 1 result (2026-11-11): reserving r15 in every compiled function (the flag is per engine) left native instructions flat (-0.2% on average) but made native zoo-richards 3-4% slower in cycles over three alternating passes, so the pinned register was dropped before the interpreter was touched; the diff is in the session scratchpad (`pinned-reg-stage1.diff`).

Absolute bytecode pointer: not applicable. `fs_tier0_loop` already keeps pc as an absolute linear-memory address (dispatch is `local.get $pc i32.load8_u`); the per-dispatch reload from the stack (`mov 0x220(%rsp),%r10` before `movzbq (%r10,%rcx,1)`) is the linear memory's base, which Wasm cannot hold as a value. Rematerialising it from vmctx instead would cost two loads (vmctx is itself reloaded from a slot 3.3 times per dispatch), so there is nothing to gain at this level.
