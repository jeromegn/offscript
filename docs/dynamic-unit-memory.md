# Bounded memory for code compiled at run time

Every distinct `eval`, `new Function` (and its generator and async
variants), `$262.evalScript`-style script and scoped function source
becomes a dynamic unit: a Wasm module compiled by Wasmtime and instantiated
into the running store (docs/runtime-split.md, "Dynamic units"). Wasmtime
keeps every instance and its compiled module until the store is dropped, so
a long-lived program that keeps evaluating new sources grew without bound:
Octane's CodeLoad, which evaluates a cache-busted copy of jQuery 1.7.2 and
of the Closure Library's base.js every iteration, kept about 2.4 MB of native
code per iteration.

## Releasing units

`dynamic::release_units` frees the eval and `Function` units (not modules,
lazy batches or script units) that nothing can run any more. It runs inside
the compiler hook, before a new unit is compiled, once the units linked
since the last pass weigh as much as the ones the last pass kept, and at
least 8 MiB (a unit weighs its compiled image, `Module::image_range`, plus
32 KiB for its instance and metadata). Passes therefore cost time in
proportion to what is compiled.

### Why a unit is unreachable

A unit's code can be reached in these ways only:

1. **Function objects.** A closure keeps its code as an index into the code
   tables, never as a function reference: `function_tables` lowers `Function`'s
   code field to an `i32` and fails if any other GC type, global or import
   could hold a code reference. The index flows from a constant in the unit's
   own code into a `Function`, and from a `Function` into the dispatcher's
   local and the scalar table's `$fs_scalar_code`, which call it at once. A
   unit's code embeds only its own indices and the runtime's.
2. **Its frames**, while it runs, including its entry and code the runtime
   called from it.
3. **The reuse map** (`State::linked`), which keeps its entry so that the same
   source runs the same instance.
4. **Anything Wasmtime holds**: function references in globals, tables, the
   GC heap's function-reference table, and host functions whose Wasm
   trampoline came from the unit's code.

So a pass:

- finds the units with a frame on the stack (`wasmtime::ferroscript::instances_on_stack`);
  they are kept;
- clears the `new` site caches of the other units: a `NewSite` global holds
  the constructor a site last saw, often the unit's own, and instance globals
  are GC roots, so without this a unit that ever constructed one of its own
  functions would keep itself. A cleared site recreates its cache on its next
  construction (the cache is created lazily on the first one anyway). Other
  unit globals are constants, regular expression and global read caches,
  template objects and, between runs, a null completion and eval environment;
  none holds a function's code;
- collects the whole GC heap and records every live `Function`'s code index
  (`wasmtime::ferroscript::gc_heap_struct_i32_values`, a walk of the copying
  collector's active space, which after a collection holds exactly the live
  objects);
- treats as unreferenced each unit not on the stack whose code-index range
  (`code_count`: its passive element segments) holds no live index;
- releases them (`wasmtime::ferroscript::release_instances`), which checks
  case 4 itself and nulls their entries in the code tables, and removes their
  entries from the reuse map: the same source evaluated later compiles again.

A unit's data stays where it is: its names are canonical (property keys are
their offsets) and strings can point into it. Code-table indices are not
reused either: a table grows by 8 bytes per function in each of its two or
three code tables, freed or not.

### What Wasmtime does

`release_instances` (vendor/wasmtime/src/runtime/store/release.rs) is
`unsafe`: the embedder vouches for references Wasmtime cannot see (case 1).
For each instance it can free it nulls the elements of the tables the caller
names that point into the instance's `VMContext`, roots its module's types in
the store (as types of host allocations, with their tracing information: GC
objects of a unit's own types can outlive it), clears the collector's cache
of where tracing information lives, deallocates the instance, unregisters its
module and code, and decrements the store's instance count, so the default
10,000-instance limit applies to live units only. An instance of the empty
module holds the slot until the next instance reuses it.

## Source text

The store used to keep every evaluated source twice: in the reuse map's key
(about 20 MB after CodeLoad's 200 iterations) and in the process's script
registry (`script_sources`, a 64 MiB least-recently-used cache that
`Function.prototype.toString` reads). The reuse map is now keyed by the
SHA-256 of a source's kind, flags, parameters and body, so the store keeps
32 bytes per unit instead of its source; a lookup hashes the source once
rather than hashing and comparing it.

A dynamic unit's compile registers its text inside
`script_sources::transient`, which hands the unit a hold on it
(`HeldScript`). Releasing a unit releases its holds, and the last release of
a text that only dynamic units registered removes it from the registry: no
function of the unit is left to print it. Anything else that registers the
same text (a program's script, a page script) makes it permanent, as does a
hold that is dropped without being released (a unit kept until its store
goes, a module, a script unit), so text is never removed while a function
can still print it. Eviction is unchanged: past 64 MiB the least recently
used text goes, and `toString` then reports a NativeFunction string as
before.

## No 32 MiB ceiling

A closure used to find its source descriptor through a 23-bit word address
packed into `Function.builtin`, so every unit's data had to lie below 32 MiB
of linear memory. Units' data is never freed and linear memory also holds
large ArrayBuffers, so the ceiling was reachable: after 64 MiB of
ArrayBuffers, `new Function('a', 'b', 'return a + b')` threw "Dynamic
compilation of this source is not supported", and CodeLoad's 31 KB of kept
data per iteration would have reached it after about 1,000 iterations.

The address is now a field of its own, `Function.source`, which costs no
memory: a `Function` was 44 bytes of header and fields in a 48-byte object
(the copying collector aligns objects to 8 bytes) and is 48 now. Closure
creation stores the address instead of or-ing it into the flag word; the
readers (`toString`, the `length` property and the lazy trampoline, which
reads the batch id after the descriptor) load it directly instead of
shifting and masking. Descriptor addresses are `i32` constants in the code,
so the limit is now 2 GiB.
