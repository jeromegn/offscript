# Large functions and Wasm local slots

YouTube's 10,801,401-byte `kevlar_base_module,kevlar_main_module,kevlar_base_sync_mod_chunk`
bundle produced outlined functions with 156,815 and 108,231 locals. Wasmtime's
validator limits a function to 50,000 locals. Outlining whole statements did not
help when one minified declaration or statement already contained most of the
temporaries. The runtime limit is unchanged.

`src/local_slots.rs` reuses exact-typed slots within straight-line basic blocks
of functions declaring at least 16,384 locals. Parameters remain unchanged.
A local is eligible only when its first access writes it and every access stays
in the same block. Structured control, branch edges, returns and exception arms
separate blocks. Values crossing those boundaries, values whose initial
zero/null can be read, and the frame-budget bookkeeping used by later landing
pads keep independent storage. Raw instruction strings make a function opaque;
frozen runtime functions are not rewritten. Unused declarations can be removed
when the instruction tree accounts for every access.

For each block and exact type, a last-use heap releases slots before the next
temporary's first definition. Pools are reset at block boundaries. Reference
nullability and nominal heap types are preserved. Instruction trees are detached
before renaming so shared compiler trees cannot be modified accidentally. Pass
state belongs to one function and is released after rewriting; no guest values,
source text or cross-program cache is retained.

The first pass runs after scalar argument lowering and before direct-call fast
paths introduce conditional arms. A second pass after outlining also handles
unoptimized output and newly created chunks. Placing the first pass later would
make the same call arguments appear to cross the fast-path/fallback branches and
prevent safe reuse. Small functions are skipped and retain their emitted code.

## Validation and measurements

The same downloaded bundle validates in lazy mode after the fix. Its largest
function has 14,024 locals; the other previously failing function has 3,882.
Total declared locals fall to 23,386 and no function exceeds the validator limit.
The emitted unit shrinks from 11,495,953 to 10,631,815 bytes. One instrumented run
spent 352 ms in the new early pass. Compilation still takes roughly two minutes,
mostly in the existing names/sources/tables phase; this is not a general page-load
speed claim. Instrumented peak RSS was about 1 GiB before and after on the shared
host, with transient scan/rewrite storage included.

`tests/js/large-local-slots.js` has one wide call with more than 50,000
pre-compaction temporaries (56,017 to 18 in the pass, 21 after call/exception
instrumentation). Its argument array is filled incrementally, so those
temporaries do not need independent lifetime-long storage. It checks normal
completion, a throw after partial evaluation, a throw before the first value,
finally effects, argument order and object identity visible to exception handlers.
The existing large-function-split regression remains in the validation selection.
Native pass tests execute Wasm to check zero initialization, loop/branch values,
exception-visible writes, GC references on the operand stack, exact types,
implicit landing-pad bookkeeping and shared instruction trees.

```sh
scripts/agent-cargo.sh test --lib -- local_slots::tests call_protocol::tests dynamic::tests --test-threads=1
FERROSCRIPT_JS_VARIANTS=default,unoptimized scripts/agent-cargo.sh test --test js_regressions -- large-local-slots large-function-split --test-threads=1
```

For large-source diagnostics, `FERROSCRIPT_SPLIT_DEBUG=1` prints bounded local
counts, and `FERROSCRIPT_UNITS_WASM_DUMP=/existing/directory` writes binary units
before caller-side validation. This preserves invalid output without forcing
large WAT trees to be printed; the option is supplied only by the trusted host.

## Final compaction for native codegen memory

The validator fix still left 14,042 locals in one 3.6 MiB outlined function on
YouTube. Cranelift's native compilation exceeded a bounded worker's allocation
budget even in its quick tier. After outlining, the final pass now reuses the
same typed slot across different straight-line regions as well. Each eligible
value is still defined and consumed wholly within one region; values crossing
control flow remain pinned. This runs for functions with at least 1,024 locals.
The early pass retains independent pools per region, preserving outlining's
input/output analysis. Tests execute both arms, nonnullable GC references,
loops, and exception-visible mutations; the cross-region test compacts 21 locals
to two while retaining the sum shared by its branches.
