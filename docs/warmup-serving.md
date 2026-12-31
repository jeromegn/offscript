# Serving while a program warms up

A tiered program starts in the interpreter, and its hot functions are compiled
in the background. For the first seconds of a large server-rendered
application, the interpreter and the bookkeeping around installing compiled
units take most of a worker's time. Two parts of that work are kept off the
request path.

## The interpreter's instruction loop carries only what instructions change

The interpreter runs a function as one WebAssembly loop. WebAssembly locals that
are written anywhere inside a loop have to be merged at its head, so each one
costs moves on every iteration, and one that holds a reference also moves
between the slots that the garbage collector reads. Scope, `this`, the active
handler and the register window change only on calls, returns, block entries and
exceptions, but were merged for every instruction.

Two nested loops separate them. The inner loop, `$dispatch`, merges the program
counter and the few values that ordinary instructions write. An instruction
that writes activation state (`ACTIVATION` in `src/tier0/runtime.rs`) continues
at the outer loop, `$activation`, which merges everything. `resume_dispatch`
chooses the target by scanning the handler's text. A handler that wrote activation
state and stayed in the inner loop would still be correct, but would bring back
the cost for every instruction.

When you add interpreter state, put it in `ACTIVATION` unless most instructions
write it.

## Installing consolidated units

After a module's units settle, they are compiled again as a few larger units.
Installing one of those requires work on objects that already exist:

1. Copy the new functions into the old entries of the code tables, for bodies
   that keep their calling convention.
2. Give live closures the new code index and its flags.
3. Release the old units that no live closure uses.

Steps 2 and 3 need every live `$Function` in the heap. `settle_installs` does
both in one walk, for all the units that a poll installed. Before it runs, the
old units are still linked, so a closure that has not been rewritten works as
before. A body that is replaced again before the walk goes straight to the last
unit.

A unit that a closure still uses is checked again after a full collection or 32
minor ones, not at every dispatch: only a collection can remove the closure.
Until then the unit's code stays mapped. At most 256 units wait at a time.

These passes read the heap through `wasmtime::offscript`:

- `gc_heap_exact_struct_refs_where` finds objects by the value of an `i32`
  field and roots only the matches.
- `gc_array_struct_i32_values` reads one `i32` field of each struct in an array.

Use them, not `ArrayRef::get` and `StructRef::field`, for anything that visits
many objects. The general accessors look up and reference-count the object's
type in the engine's registry on each call. The workers of a server share an
engine and its registry lock. With four workers warming up on a Next.js page,
these passes took up to 80% of each worker's time in some seconds; they now take
5 to 20%.

`OFFSCRIPT_TIER_STATS=1` logs `offscript-tier-settle` with the closures
rewritten, the units released and the time taken.
