# Spills and moves, broken down (2026-11-11, measurement only)

Executed instructions from the LBR profiles of docs/runtime-code-classes.md
(`d0d55113`, hoisting off), the spills/moves class split by what each
instruction does. GC-reference stack traffic is told apart by width: the
safepoint pass stores and reloads 32-bit references (`mov %edx,0x10(%rsp)`),
the register allocator spills whole 64-bit registers. vmctx is tracked from
`%rdi` at entry through copies and its spill slot. Shares are of all
executed Wasm instructions.

| | app-objects | tooling-acorn | app-json | zoo-richards, interpreter |
| --- | ---: | ---: | ---: | ---: |
| Whole class | 19.7% | 19.9% | 19.7% | 33.1% |
| (a) GC reference stores at entry (parameters) | 1.0% | 0.9% | 1.0% | 0.3% |
| (a) other GC reference stores | 0.8% | 0.9% | 1.0% | 2.3% |
| (a) GC reference reloads | 2.1% | 2.2% | 2.6% | 2.6% |
| (b) vmctx spills and reloads | 1.7% | 1.3% | 1.1% | 7.3% |
| (b) other 64-bit spills and reloads | 4.0% | 5.0% | 3.5% | 11.4% |
| (c) argument setup before calls | 1.5% | 1.7% | 1.6% | 0.1% |
| (c) parameter moves at entry | 1.6% | 1.2% | 1.3% | 1.5% |
| (c) result moves, edge moves | 0.6% | 0.4% | 0.7% | 0.3% |
| (c) 32-bit copies (zero extension) | 3.0% | 3.9% | 3.0% | 4.1% |
| (c) other 64-bit copies | 3.3% | 2.4% | 3.8% | 3.3% |

(d) The interpreter's `fs_tier0_loop` alone: 25.5% of zoo-richards'
executed instructions are its spills and moves: vmctx 6.7%, other 64-bit
spills and reloads 10.6% (the dispatch state kept in stack slots), GC
references 4.5%, copies 3.7%.

The 32-bit copies are mostly `mov %ecx,%r12d` before `mov
0x1c(%r13,%r12,1),...`: the zero extension of a GC reference that a 32-bit
load produced (2.7% of acorn's instructions feed the next instruction's
index). A 32-bit `mov` load already zeroes the upper half on x86-64, but the
x64 backend's `value32_zeros_upper32` lists only ALU results, not loads, so
`uextend` of a loaded i32 costs a copy.

The fast-path split of `fs_tier0_push` (scratchpad `push-split.diff`) removed
spills as well: the old fast path saved five callee-saved registers, moved
three parameters into them, spilled two values and reloaded three; the new
one has none of these (47 -> 29 instructions per call).
