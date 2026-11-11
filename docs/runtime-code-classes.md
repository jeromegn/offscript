# Where the runtime's machine instructions go (2026-11-11)

A classification of the executed machine code of three native workloads and
one interpreter-only workload, after the Wasm GC address check was removed
(docs/gc-array-access.md), and two changes it led to.

## Method

Release CLI of `d0d55113` (round 3 of docs/gc-array-access.md, with
`FERROSCRIPT_HOIST_ARRAY_LENGTHS=0`, the shipping default). Each workload's
`.n.js` ran under `perf record -j any,u -e cycles:u -F 3000` (three runs,
two for zoo-richards). Each branch-stack record names two consecutive taken
branches; the instructions between the older one's target and the newer
one's source ran exactly once, so the records give exact samples of executed
instructions, without the skid of a sampled instruction pointer (perf on
this host has no precise sampling: IBS needs a lower `perf_event_paranoid`).
Every instruction of the runtime's and the unit's `.cwasm` (ELFs with
symbols) is classified by `objdump` text and a small dataflow over each
function (which registers hold the vmctx, the GC heap base, the type-id
array, a header, a length). Tools: `prof/` in the session's scratch
directory (`proflbr.sh`, `classify.py`, `lbr.py`, `traps.py`,
`boolthread.py`, `pattern.py`).

Classes:

- **entry/exit**: push/pop, frame setup, the stack-limit check (five
  instructions), callee-saved register saves and restores, `ret`.
- **spills/moves**: register-to-register moves and stack-slot stores and
  reloads outside the prologue and epilogue (parameter spills, edge copies,
  vmctx reloads).
- **loads/stores**: other memory accesses (object fields, array elements,
  linear memory, vmctx fields).
- **arith**, **address arith** (`lea`), **compare** and **branches**:
  real work as far as this classification can tell.
- **type checks**: header loads (offsets 0 and 4), the type-id array
  pointer (vmctx + 0x28) and entry loads, low-bit (`i31`/immediate) tests,
  and the compares and branches on them.
- **null/zero tests**: `test r,r` and its branch; mostly reference null
  tests (inside `ref.test`, or a nullable field), some integer tests.
- **booleans**: `setcc`, the `movzx` of its result, tests of it.
- **heap base**: the two loads vmctx -> store context -> GC heap base.
- **bounds checks**: array length loads and compares.

## Executed instructions by class

Share of executed Wasm-code instructions (runtime plus the workload's unit;
the runtime alone is within a point or two, except tooling-acorn's unit,
29% of its instructions):

| Class | app-objects | tooling-acorn | app-json | zoo-richards, interpreter |
| --- | ---: | ---: | ---: | ---: |
| entry/exit | 19.8% | 18.2% | 16.1% | 13.6% |
| spills/moves | 19.7% | 19.9% | 19.7% | 33.1% |
| loads/stores | 10.5% | 13.5% | 12.1% | 14.0% |
| arith | 10.4% | 8.2% | 11.7% | 10.0% |
| type checks | 8.9% | 10.7% | 6.0% | 4.3% |
| null/zero tests | 8.6% | 9.9% | 7.3% | 6.3% |
| compare | 5.3% | 5.2% | 7.6% | 5.2% |
| branches | 4.8% | 4.7% | 6.3% | 3.6% |
| address arith | 3.4% | 2.5% | 4.9% | 3.9% |
| booleans | 2.4% | 1.4% | 2.5% | 1.0% |
| heap base | 2.3% | 2.1% | 1.7% | 1.1% |
| jumps | 1.4% | 1.3% | 2.1% | 2.8% |
| bounds checks | 1.3% | 1.3% | 0.9% | 0.3% |
| call/return | 1.2% | 1.2% | 1.0% | 0.8% |

Sampled cycles (instruction pointer moved back one instruction for skid)
put more weight on loads (19-28% native, 35% interpreter: cache misses on
object fields) and slightly less on everything else; the order of the
remaining classes is the same.

Conditional branches to trap stubs (`ud2`) with their compare, from the
same records: stack-limit checks 1.5-2.0% (two of the prologue's five
instructions), array bounds checks 1.5% (app-objects), 1.5% (acorn), 3.1%
(app-json), 0.7% (interpreter), null traps 0.8-1.3%, others 0.6-1.1%.
Within type checks: the branch 1.6-2.6%, the low-bit test 0.8-1.6%, the
compare 0.8-1.2%, the header load 0.8-1.4%, the type-id array pointer
0.5-0.9% and the type-id entry 0.6-0.9%.

The 2026-11-09 classification sampled cycles with a different classifier,
so a comparison is indicative only: entry/exit is about where it was (21-24%
then); type checks (16-18% then) are now 6-11% plus part of the null tests,
after the branch-fact pass; bounds checks are a compare and a branch; spills
and moves remain the second-largest class.

## Avoidable work found, and what was done

Measured patterns (executed share, native):

| Pattern | Share | Status |
| --- | ---: | --- |
| A load folded into `cmp`/`add` whose address is `base + ref + disp` computed into a register first (`mov; add; cmp 0xc(reg)`): every sunk array length load | 0.4-0.7% (+0.1% copies) | done (1) |
| A boolean materialized (`setcc`, `movzx`), passed to a block that only tests it | 0.8-1.0% | done (2) |
| Type-id array pointer reloaded from vmctx per function | 0.5-0.9% | not done |
| GC heap base through the store context (two loads per function) | 1.7-2.3% | not done |
| Bounds checks a loop condition proves (`while i < n` over a fresh array of length `n`) | part of 0.9-3.1% | not done |

### 1. Full address folding for sunk loads (x64)

Cranelift's x64 backend lowers an ordinary load's address with the ISLE
`to_amode` rules, which look through nested `iadd`s for a base, an index and
a displacement. A load *sunk* into another instruction (the length operand of
a bounds check's `cmp`, a field added or compared directly) went through the
older `lower_to_amode`, which looks one `iadd` deep: `load (iadd (iadd
heap_base (uextend ref)) 12)` became `mov %edx,%r8d; add %r13,%r8; cmp
0xc(%r8),%edi` instead of `cmp 0xc(%r13,%rdx,1),%edi`. `sink_load`
(`vendor/cranelift-codegen/src/isa/x64/lower/isle.rs`) now calls `to_amode`.
Instruction selection only: the same address, the same flags, the load still
sunk exactly where it was. `FERROSCRIPT_SINK_LOAD_AMODE=0` restores the old
path.

### 2. Branching past a block that only tests a passed value

`ref.test` results and other conditions merged at a join become an `i32`
block parameter that the join block only branches on; the predecessor
materializes the condition (`cmp; sete; movzx; jmp`) and the join tests it
(`test; je`). The branch-fact pass (`vendor/cranelift-codegen/src/
branch_facts.rs`) already threads such an edge when the outcome is known on
it; `branch_past` now handles the unknown case: an unconditional `jump B(v,
...)` into a threadable block (pure, its values used nowhere else, not a
loop header) whose only instruction is `brif p, a(..), b(..)` becomes `brif
v, a(..), b(..)` with B's parameters replaced by the jump's arguments.
Values B's `brif` passes on are its parameters or defined outside B, and so
dominate B and every predecessor of B. The new edges carry the condition as
a fact (as any `brif`'s do) and are threaded further when that decides
something. B keeps its other predecessors, or becomes unreachable and is
removed. `FERROSCRIPT_BRANCH_PAST=0` turns it off.

### Measured

Same release binary (main `b2a386e2` + this branch), separate caches,
`FERROSCRIPT_HOIST_ARRAY_LENGTHS=0`; instructions are `.n.js` minus `.0.js`
(as in docs/gc-array-access.md).

| Workload | Both off (G) | (1) only | (1) + (2) | Change |
| --- | ---: | ---: | ---: | ---: |
| app-objects | 9.8034 | 9.6972 | 9.6620 | -1.44% |
| app-json | 17.1043 | 16.8927 | 16.8562 | -1.45% |
| app-text | 7.6619 | 7.6022 | 7.5887 | -0.96% |
| app-functional | 12.4212 | 12.3311 | 12.3009 | -0.97% |
| app-mapset | 8.3206 | 8.2301 | 8.1988 | -1.46% |
| tooling-acorn | 9.6900 | 9.6110 | 9.5985 | -0.94% |
| tooling-prettier | 12.9959 | 12.9032 | 12.8740 | -0.94% |
| octane-regexp | 7.4275 | 7.3761 | 7.3551 | -0.97% |
| zoo-richards | 7.2454 | 7.1503 | 7.1340 | -1.54% |
| zoo-raytrace | 7.8349 | 7.7671 | 7.7566 | -1.00% |
| zoo-navier-stokes | 7.9657 | 7.8903 | 7.9026 | -0.79% |
| zoo-richards, interpreter | 27.5413 | 27.3313 | 27.2995 | -0.88% |
| app-objects, interpreter | 19.9609 | 19.7562 | 19.7242 | -1.19% |

Runtime `.cwasm` 11,746,328 -> 11,734,040 -> 11,729,944 bytes (-0.14%);
compiling the runtime 44.28 -> 44.20 -> 44.05 G instructions (-0.5%); unit
compiles tooling-acorn 11.594 -> 11.512 G (-0.7%), zoo-richards 1.495 ->
1.483 G (-0.8%).

Cycles (three alternating runs, minimum, load average about 11): app-objects
2.276 -> 2.285 G, tooling-acorn 3.061 -> 3.056 G, app-json 4.058 -> 4.074
G, zoo-richards 1.780 -> 1.790 G: unchanged within noise. The removed
instructions are a register `add`, copies and a `setcc`/`movzx`/`test`,
which cost little on this core; the gain is in instructions and code size.

## Remaining classes and what they could give

Estimates of executed instructions (native unless stated), with the evidence
above; none was started in this round.

- **Function entry and exit, 16-20% (14% interpreter).** Five callee-saved
  saves and restores in most runtime functions, the frame, and the
  five-instruction stack-limit check. Leaner prologues for functions that
  need no callee-saved registers on their hot path (shrink-wrapping) or more
  inlining of small runtime helpers: perhaps 5-8%; a calling-convention and
  register-allocator project.
- **Spills and moves, 20% (33% interpreter).** Visible patterns: parameters
  spilled at entry and reloaded on every exit edge (`mov 0x18(%rsp),%rcx;
  mov 0x8(%rsp),%rsi; ...; jmp` before shared tails), the vmctx reloaded from
  its slot before each use. Perhaps 4-8% with better edge-move placement or
  rematerialization; register-allocator work.
- **Type checks and null tests, 12-20%.** The checks a function needs are
  mostly real dispatch. Avoidable parts: the type-id array pointer
  (0.5-0.9%: store the module's type ids inline in the vmctx, one load
  instead of two), null and low-bit tests that a combined range test could
  replace (one branch instead of two: about 0.5-1%, cycles more than
  instructions).
- **GC heap base, 1.7-2.3%.** Two dependent loads per function (vmctx ->
  store context -> base). A copy of the base in each instance's vmctx would
  halve it (about 1%), sound only while the base cannot change after
  instantiation, which needs an argument about every way the GC heap is
  created or replaced.
- **Bounds checks, 1.5-3.1% (compare and branch).** Copy loops over a fresh
  array (`let bytes = [0; count]; while k < count { bytes[k] = ... }`) and
  `while i < len!(a)` loops are provable with a non-negative induction
  variable and a length fact, in the branch-fact pass: perhaps a third of
  them, 0.5-1%. Many copy loops in the runtime could also become
  `array.copy`.
- **Booleans, 1-2.5% remaining** after (2): conditions combined with `&&`
  across blocks and materialized for calls or returns.
