# Function entry/exit: a shrink-wrapping ceiling (2026-11-11, measurement only)

From the LBR branch-stack profiles of docs/runtime-code-classes.md (release
CLI `d0d55113`, hoisting off): a *complete activation* is a branch into a
function's first instruction followed, in the same 16-entry branch stack,
by its own ranges up to a `ret` in it. For each, the path was checked for a
call (or tail jump) out of the function and for any use of a callee-saved
register (rbx, r12-r15) outside the prologue and epilogue. "Removable"
entry/exit instructions are the stack-limit check, `sub`/`add rsp` and the
callee-saved saves and restores; the frame (`push rbp`, `mov`, `pop`,
`ret`) stays, since Wasmtime walks frames.

| | app-objects | tooling-acorn | app-json | zoo-richards, interpreter |
| --- | ---: | ---: | ---: | ---: |
| Removable entry/exit, share of executed instructions | 13.9% | 11.8% | 11.3% | 9.5% |
| ... of which seen on complete activations | 39% | 43% | 34% | 69% |
| Leaf path, no callee-saved register used: share of executed instructions | 1.2% | 1.3% | 0.7% | 0.7% |
| Any leaf path (no call): share of executed instructions | 4.8% | 4.9% | 3.1% | 6.5% |

The first ceiling is shrink-wrapping alone (saves only where the path needs
them); the second assumes leaf paths could also be allocated without
callee-saved registers. Both count only the activations seen whole, so they
are lower bounds; the unseen ones are longer and mostly make calls.

Top functions by removable entry/exit on leaf paths (share of all removable
entry/exit): tooling-acorn fs_read_method_at 5.5%, strict_equal 4.5%,
fs_unit_read_at 3.9%, fs_read_other_shape_at 3.3%,
fs_read_named_property_at 2.5%; app-objects fs_read_chain_direct 2.6%,
strict_equal 2.5%, fs_string_write, fs_property_transition_flags,
fs_string_equals_memory, fs_string_hash 1.5% each; app-json fs_json_reserve
2.9%, fs_string_hash 2.7%, fs_compact_store 2.0%; interpreter fs_tier0_push
19.8%, fs_read_named_property_at 17.8%, fs_tier0_init 8.3%, loose_equal
6.0%, fs_tier0_receiver 5.2%. Nearly all of them use a callee-saved register
on the leaf path (register pressure from their slow paths).

Cycles: no result. The one experiment (a fast-path wrapper for
fs_read_method_at in vendor/jawsm/src/wasm.rs, with the slow body out of
line) did not change the compiled code: that function's body is a
hand-written WAT body in src/lookups.rs, which replaces the DSL's. Not
repeated within the time box.
