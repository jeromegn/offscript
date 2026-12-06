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

- finds the units with a frame on the stack (`wasmtime::offscript::instances_on_stack`);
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
  (`wasmtime::offscript::gc_heap_struct_i32_values`, a walk of the copying
  collector's active space, which after a collection holds exactly the live
  objects);
- treats as unreferenced each unit not on the stack whose code-index range
  (`code_count`: its passive element segments) holds no live index;
- releases them (`wasmtime::offscript::release_instances`), which checks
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

## Measurements

Release builds (thin LTO) of `741bf41b` and of this branch, on a shared,
loaded host, each run pinned to two CPUs. Peak RSS is `wait4`'s `ru_maxrss`
(`bench/rsswrap.c`); the resident set at the end and its split come from
sampling `/proc/PID/smaps` once a second (anonymous executable mappings are
compiled code, anonymous read-only ones its metadata, `rw` the allocator's
heap; mappings of 64 MiB or more are the GC heap and linear memory).
Instructions are `perf stat -e instructions:u` of the whole process; wall
times on this host varied by 2x between identical runs, so the instruction
counts and CPU times are the ones to compare.

Octane CodeLoad, 200 iterations (an iteration evaluates a new 8 KB Closure
Library source and a new 95 KB jQuery source):

| | 741bf41b | This branch |
| --- | ---: | ---: |
| Peak RSS | 838 MiB | 264 MiB |
| RSS at the end | 816 MiB | 227 MiB |
| of which compiled code (`r-x`) and its metadata (`r--`) | 302 + 158 MiB | 39 + 26 MiB |
| Instructions per iteration (200 minus 0 iterations) | 6.693 G | 6.695 G (+0.03%) |
| Process CPU time | 199 s | 190 s |

The Closure Library units stay: each iteration declares a new global
namespace (`goog<hash>`), whose functions the program keeps, as any engine
would. Release passes cost about 1 to 3 ms each, every 8 MiB or so of compiled
code; per-eval compile cost is otherwise unchanged (about 0.3 s in Offscript and
0.25 s in Wasmtime for each jQuery source).

Distinct sources (`new Function` and indirect eval of a function expression,
alternately, each with a different constant; 16 functions kept at a time):

| | 741bf41b | This branch |
| --- | ---: | ---: |
| 9,000 sources: peak RSS | 460 MiB | 74 MiB |
| 9,000 sources: RSS at the end | 454 MiB | 39 MiB |
| 9,000 sources: instructions per eval | 33.4 M | 33.5 M (+0.4%) |
| 9,000 sources: CPU per eval | 6.4 ms | 6.6 ms |
| 30,000 sources | fails at the 10,001st ("instance count too high") | peak 71 MiB, 74 MiB at the end, 5.2 ms CPU per eval |

The YouTube watch page's base script (`page-youtube-base`) run with `--lazy`
from an empty cache compiles 26 batches at run time (3.8 MB of Wasm). They are
the program's own functions and are never released. Seven cold runs of each
binary peaked at 404-519 MiB (741bf41b) and 433-506 MiB (this branch), within
the run-to-run spread of parallel compilation; instruction counts agree
(139.25 G and 139.17 G). The peak is the top-level unit's compile (the
mappings of 64 MiB or more reach 220-310 MiB while it runs), not the batches:
at the end the process holds about 25 MiB of code, 16 MiB of code metadata
and 80 MiB of heap. Warm runs (cached native code) peak at 55-67 MiB with both.

## What remains

- Unit data is never freed: CodeLoad keeps about 31 KB of linear memory per
  iteration (new names from cache-busted identifiers, strings, descriptors).
  Freeing it needs liveness for canonical names and static strings.
- Code-table indices are not reused: each released function leaves 8 bytes
  in each of the two or three code tables (CodeLoad: about 600 functions per
  iteration). Reuse would need units compiled with relocatable code indices,
  as the position-independent script cache does.
- Released instances' module types stay registered in the store, deduplicated
  by type, so this is bounded by the distinct types units use.
- A unit that some kept unit's global read cache still refers to through a
  deleted global binding, or whose function a runtime-level cache (a `new`
  site in the prelude) last saw, stays until that cache moves on.
- Units are only released while a program is compiling new ones; a store
  that stops evaluating keeps what it has until then.
- Per-eval compile cost is unchanged: for CodeLoad's jQuery source the
  largest Offscript phases are numeric locals (68 ms), lexical bindings (34 ms),
  encoding (34 ms) and parsing (32 ms), and Wasmtime's quick tier takes
  about 250 ms. Nothing in them is specific to dynamic units.
