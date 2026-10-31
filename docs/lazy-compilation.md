# Compiled-code cache and lazy compilation

Status: the cache, page units (one unit per page, an entry per script,
inline scripts compiled at load) and linked script units (one cached unit
per external script, reused across pages) are implemented for the CLI and
for hosts; full relocation and lazy compilation are designs. Lazy
compilation is measured by simulation, not implemented. Order agreed: page
units, then per-script units, then lazy stubs and batches (after the
big-scripts lane's giant-function splitting, since both act on `base.js`'s
1.24 MB top-level wrapper).

## Deployment model

A browser runs a page on QuickJS-in-Wasm at once, compiles the page's
scripts with Ferroscript in the background and caches the results. A later
visit runs on Ferroscript only if all of the page's external scripts are
cached (a realm cannot mix engines). Its inline scripts, small and different
on each visit, are compiled at load time, and `eval`/`Function` need the
run-time compiler. Budgets: under 1 s for most scripts, and as little memory
as possible.

So the paths that matter are:

1. **Cached visit**: load native code, instantiate, run the top level.
   Latency and resident memory.
2. **Inline scripts at load**: compile and run an uncached script while the
   page loads. Latency.
3. **Background compile** of external scripts: total work and peak memory,
   off the critical path but on the user's machine.
4. **Per page**: what every page pays for the linked runtime.

## Measurements

Setup: a shared 32-CPU host with other work running, two pinned CPUs
(`taskset -c 20,21`) and a 14 GiB memory limit; Ferroscript at trunk
`da60ece` plus this prototype, shipping options, warm runtime cache.
`FERROSCRIPT_LOAD_TIMINGS=1` prints each phase's time and the process's
resident memory, split into anonymous and file-backed pages (mapped native
code is file-backed: shared between processes through the page cache and
reclaimable), and the peak. Times are from process start. Without a DOM the
YouTube scripts throw at their first `window` reference, so each is run after
a 9 KB inert DOM shim (plain objects and no-op functions for `document`,
`window`, `navigator`, observers, storage and so on). With it, `base.js`
completes its top level; `webcomponents-sd.js` and
`web-animations-next-lite.min.js` still stop partway. The shim alone costs
0.26 s cold and 4 ms cached, and is included in the cold numbers below.

### Cold and cached loads

| Script | Size | Cold: Ferroscript | Cold: Wasmtime | Cold peak RSS | Cached: total | Cached: peak RSS (anon) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `base.js` (player) | 2,659 KB | 26.2 s | 35.6 s | 10.8 GiB | 114–232 ms | 55–79 MiB (19.0) |
| `inline0.js` | 761 KB | 0.19 s | 0.18 s | 125 MiB | 25 ms | 22 MiB (5.8) |
| `inline1.js` | 117 KB | 0.08 s | 0.06 s | 93 MiB | 9–12 ms | 20 MiB (4.5) |
| `webcomponents-sd.js` | 79 KB | 0.37 s | 0.87 s | 378 MiB | 10–14 ms | 23 MiB (4.6) |
| `web-animations-next-lite.min.js` | 51 KB | 0.26 s | 0.60 s | 303 MiB | 9–12 ms | 22 MiB (4.5) |
| `inline2.js` | 43 KB | 0.05 s | 0.01 s | 76 MiB | 7 ms | 20 MiB (4.1) |
| `spf.js` | 38 KB | 0.23 s | 0.57 s | 280 MiB | 9–12 ms | 22 MiB (4.4) |
| `network.js` | 14 KB | 0.11 s | 0.27 s | 174 MiB | 8–12 ms | 21 MiB (4.2) |
| `scheduler.js` | 8 KB | 0.09 s | 0.21 s | 151 MiB | 7–10 ms | 21 MiB (4.2) |
| `intersection-observer.min.js` | 6 KB | 0.08 s | 0.17 s | 142 MiB | 7 ms | 20 MiB (4.1) |

Cached totals are from process start; ranges are repeated runs as the
host's load changed (the same `base.js` top level took 71 ms in one series
and 137–141 ms in another). Peak RSS includes 14–37 MiB of file-backed
pages; the anonymous memory at the end is stable between runs.

(The inline rows are the scripts alone, without the shim; they throw at
their first `window` reference after a few statements, so they show the
compile cost, not their full top level.)

The cached `base.js` visit breaks down into engine creation 1–5 ms, mapping
its native code 37–79 ms (93.5 MB of native code for a 15.3 MB unit; Wasmtime
reads its per-function metadata), mapping the runtime's 2.3 ms,
instantiating both 2.9 ms and the top level 71–141 ms. The first statement
runs 45–90 ms after process start. The small scripts' cached processes hold
about 4–6 MiB of anonymous memory; the rest of their resident memory is
file-backed: the executable and the pages of native code that ran.

### Per-page fixed memory

`FERROSCRIPT_LOAD_PAGES=N` runs the program in N stores of one process, all
kept alive, as N pages would be:

| Program | Per extra page: anon RSS | Time | Runtime linear memory | Table elements |
| --- | ---: | ---: | ---: | ---: |
| `print(1)` | 0.55 MiB | 1.4 ms | 0.25 MiB | 2,044 |
| shim + `print(1)` | 0.63 MiB | 1.5 ms | 0.31 MiB | 2,342 |
| shim + `inline0.js` | 1.03 MiB | 2.6 ms | 0.56 MiB | 2,346 |
| shim + `base.js` | 7.7 MiB | 86 ms | 1.94 MiB | 34,734 |

The runtime's native code (9.6 MB) is mapped once per process and shared
between processes through the page cache; per page there is its instance:
the 0.25 MiB linear memory (the runtime's data), its two code tables
(16 KiB), globals, and the GC objects the builtins and preludes create. The
rest of `base.js`'s 7.7 MiB is its own data (1.7 MiB of strings and
descriptors copied into linear memory), its table entries and the objects
its top level creates.

### What runs at load

`FERROSCRIPT_PROBE_FUNCTIONS=<file>` (`src/function_probe.rs`, a measurement
aid) makes every source function report its first call:

| Script | Functions | Ran at load | Text of functions that never ran |
| --- | ---: | ---: | ---: |
| `base.js` | 14,356 | 161 (1.1%) | 1,400 KB of 2,659 KB (53%) |
| `webcomponents-sd.js` | 535 | 20 | 73% |
| `web-animations-next-lite.min.js` | 347 | 26 | 81% |
| `spf.js` | 277 | 21 | 63% |
| `network.js` | 83 | 14 | 65% |
| `scheduler.js` | 59 | 8 | 67% |
| `intersection-observer.min.js` | 37 | 1 | 66% |
| `inline0.js` | 2 | 2 | 0% |
| `inline2.js` | 1 | 1 | 0% |
| `inline1.js` | 0 | 0 | — |

Class constructors have no span of their own and are counted in their
enclosing function. In `base.js` that is the player's one IIFE, whose own
text (its top-level statements, 1,353 class declarations with their
constructors and fields) is 1,241 KB and runs at load.

To estimate lazy compilation, `base.js`'s 11,837 outermost never-run
function bodies were emptied in its source (803 KB left) and the result
measured the same way. It still completes its top level:

| `base.js` | Eager (today) | Load-time code only |
| --- | ---: | ---: |
| Cold: Ferroscript | 26.2 s | 18.0 s |
| Cold: Wasmtime | 35.6 s | 15.7 s |
| Cold: peak RSS | 10.8 GiB | 5.0 GiB |
| Unit / native code | 15.3 / 93.5 MB | 5.6 MB / — |
| Cached: mapping native code | 37–79 ms | 10–36 ms |
| Cached: total (same series) | 216–232 ms | 167–268 ms |
| Cached: anon RSS at end | 19.0 MiB | 13.4 MiB |
| Cached: peak RSS (same series) | 55 MiB | 46 MiB |

### Conclusions

1. **The cache is what makes Ferroscript viable for pages.** A cached
   `base.js` visit takes 0.12–0.23 s from process start and 19 MiB of
   anonymous memory; every smaller script takes under 15 ms. It needs no
   Ferroscript compiler at all.
2. **Lazy compilation does not help inline scripts.** Their code is top-level
   statements and data (`inline0.js` is mostly one `ytcfg.set({...})`
   literal); 0.06–0.38 s cold, within budget. What helps them is faster
   compilation of straight-line top-level code.
3. **Lazy compilation helps libraries**: 63–81% of the function text of the
   smaller libraries and 53% of `base.js` never run at load. For `base.js`
   it cuts the cold compile from 62 s to 34 s and its peak from 10.8 to
   5.0 GiB, and a cached visit from 19.0 to 13.4 MiB anonymous memory and
   its native-code mapping by about two thirds. On a cached visit the native
   code of never-run functions is mapped but never touched, so most of that
   saving is Wasmtime's per-function metadata.
4. **`base.js` stays far over budget uncached either way**: its 1.2 MB IIFE
   top level is the cost (the big-scripts lane: splitting giant functions,
   code size, Wasmtime settings). The background compile must bound its peak
   memory, which means compiling a script in parts.
5. **A page pays about 0.55 MiB and 1.4 ms** for the linked runtime, plus
   its scripts' own data and objects; the runtime's code is shared.

## The compiled-code cache

### Keys

A compiled unit is a pure function of the source text, the compiler build
(which fixes the runtime it links against and every pass) and the compiler
options. Native code is a pure function of the unit's Wasm and the engine
configuration (Wasmtime version and settings, which
`Engine::precompile_compatibility_hash` covers). Three entries:

| Entry | Key | Contents |
| --- | --- | --- |
| runtime native code | runtime id, engine hash | one per browser build; shared by every page |
| script native code | source hash, compiler build, options, engine hash | what a cached visit maps |
| script unit (optional) | source hash, compiler build, options | Wasm, to remake native code after an engine change without Ferroscript |

A cached visit looks up native code by the source hash directly, so it never
reads, hashes or holds the unit's Wasm (in the prototype, checking the
source and reading the unit took 0.21 s and 15 MB for `base.js` before
native code was keyed by source). The runtime id is implied by the compiler build, and
the unit's imports name it, so a unit can only link against its runtime.

Sources and Wasm are hashed with SHA-256 (`s<hash>` for a script,
`g<hash>` for a page: the hash of its scripts' count and hashes in order,
`n<hash>` for a Wasm module). A browser should also partition the cache by
origin (or by the script's URL) as it does its HTTP cache.

### Host API

```rust
/// What identifies compiled code. Every field is part of the key.
pub struct CodeKey {
    pub source: [u8; 32],     // SHA-256 of the script text
    pub compiler: CompilerId, // Ferroscript build, which fixes the runtime id
    pub options: u32,         // JavascriptOptions bits
    pub engine: u64,          // Engine::precompile_compatibility_hash
}

/// A trusted local store of native code; the host implements it.
pub trait CodeStore {
    /// An open file whose contents never change while it exists (replaced
    /// only by rename), or None.
    fn open(&self, key: &CodeKey) -> Option<std::fs::File>;
    fn store(&self, key: &CodeKey, native: &[u8]);
}

// Background: compile, then precompile, then store.
let unit = ferroscript::units::compile_script(source, options)?;
let native = engine.precompile_module(&unit.wasm)?;
code_store.store(&key, &native);

// A cached visit: map, instantiate, run.
let module = unsafe { wasmtime::Module::deserialize_open_file(&engine, file)? };
let (runtime, unit) = ferroscript::units::instantiate(&mut store, &linker, &runtime_module, &module)?;
```

The browser keeps each script's text itself and answers the units'
`script_source` import (`Function.prototype.toString`) from it, by the
(hash, length) identity units carry.

### Trust

Native code is executable: it must come only from a store the user's own
compiler wrote. The CLI's store is its private runtime cache
(`src/runtime_cache.rs`): a 0700 directory owned by the user, 0600 regular
files with one link, opened without following links, written to a temporary
name and renamed, never written in place. That last property is what makes
mapping sound: `deserialize_open_file` maps the file copy-on-write, and the
module reads it for its whole life. Code from the network (another
machine's compile) must never be loaded this way; at most a unit's Wasm
could be, then compiled locally.

### Bounds and invalidation

Entries carry the compiler build (`-p<path>-b<build>`): storing a new
build's runtime retires every entry of older builds of the same executable,
units included. Units are bounded separately from runtimes, by bytes
(512 MiB in the CLI), least recently used first: a hit touches the
file's modification time. A browser would apply its own quota and eviction
to the same keys.

### The implementation

`run` of a JavaScript-mode `.js` script (linked, as by default), or of a
page (below), now:

1. maps the program's native code by its scripts' hashes
   (`run_cached_program`, `units::cached_program_module`) and runs it: no
   parsing, checking, Ferroscript or Wasmtime compilation;
2. otherwise compiles it (`units::compile_program_cached`, which keeps the
   unit's Wasm by the same key), and stores its native code by that key and
   by Wasm hash (`units::cached_module_for`).

Running any `.wasm`, linked or whole, maps or stores its native code by Wasm
hash (`cached_module`), and the runtime's native code is mapped rather than
read into memory. Module graphs, TypeScript and `compile` are unchanged.
`tests/cli.rs` covers hits, misses, `toString` on a hit, a compiled unit's
native code and pages.

### Pages with several scripts

A program unit assumes it is the first unit in its store: its data starts
at the runtime's data end and its code-table indices at the runtime's table
length, both compile-time constants. Dynamic units (eval, `Function`) are
compiled against a running store's state, so they cannot be cached at all.
A page needs several scripts in one store: its external scripts in document
order, interleaved with inline scripts compiled at load.

1. **One page unit** (implemented): `units::compile_page` compiles a page's
   external scripts, in document order, as one unit. Each script's top
   level is its own function (translated as top-level code, then renamed
   `fs_script_<k>`; the passes treat these as they treat `init`), so each
   script is hoisted on its own: it declares its functions and vars, and its
   global declarations are checked for conflicts, when its turn comes, not
   when the page starts. The unit's exports (`units::PAGE_*`):

   | Export | |
   | --- | --- |
   | `ferroscript.page.start` | link the unit, start the runtime |
   | `ferroscript.page.script(k) -> i32` | run script k, then a microtask checkpoint; an uncaught exception is reported as `run` reports one, counted, and returns 1 |
   | `ferroscript.page.inline(length) -> i32` | run an inline script whose UTF-16 text the host wrote at the runtime's scratch offset: compiled now as a dynamic unit (`DynamicKind::Script`), not cached; then a checkpoint |
   | `ferroscript.page.finish` | the event loop (thenables, timers, polling) |
   | `ferroscript.page.scripts`, `ferroscript.page.failures` | globals: the script count, the scripts that threw |
   | `wasi:cli/run` | start, every script in order, finish |

   Hosts call `host::run_page` with the external scripts and their order
   among inline ones, or drive the exports themselves
   (`units::run_inline_script` writes and runs one inline script). The page
   is cached under the hash of its external scripts' hashes in order, so
   any change to any of them recompiles the whole page unit. The CLI runs a
   page as `ferroscript run a.js --inline b.js c.js`: every positional script
   is external, `--inline` ones are compiled when their turn comes.

   A YouTube watch page's scripts this way (the shim, `scheduler.js`,
   `network.js`, `spf.js` and `base.js` external; `inline0.js`, `inline1.js`
   and `inline2.js` inline, interleaved): the first run compiles the page
   unit in 35.7 s + 44.0 s (11.0 GiB peak); a cached visit takes 0.72–0.80 s
   from process start, of which mapping native code 56–69 ms, instantiating
   5–7 ms and the scripts 0.64–0.73 s, almost all of it compiling the three
   inline scripts (0.58 s when compiled alone; `inline0.js` is 761 KB) on
   the run-time compiler, which also leaves the process at 115 MiB of
   anonymous memory (195 MiB peak) against 16 MiB before them. So on a
   cached visit, inline scripts are now the load-time cost, both in latency
   and in memory.
2. **Linked script units** (implemented; what `run_page` and the CLI now
   use): every external script is its own unit, cached on its own, so a
   script shared by many pages is compiled once and a changed script does
   not invalidate the page's other scripts. See below.

### Linked script units

A unit's code embeds three facts about the store it links into: where its
data lies (string literals, function descriptors, per-site caches), where
its functions start in the code tables, and the offsets of the names it
uses, which are property keys and must be canonical (one string, one
offset, store-wide). Dynamic units are compiled against a running store's
values of all three. A linked script unit is a dynamic unit of the Script
kind (ScriptEvaluation: the script's own global declaration instantiation),
compiled the same way, whose native code and link record (its data, its new
names and the three values it was compiled for) are cached. It can link
into any store in the same link state, and a store reaches the same state
by linking the same scripts in the same order after the same bootstrap.

A page then runs as (`host::run_page`):

1. Instantiate the runtime and a bootstrap page unit (a page unit without
   scripts: `PAGE_START`, `PAGE_LINKED`, `PAGE_INLINE`, `PAGE_FINISH`).
2. Link every external script before any runs, largest first: for each, the
   link chain is the SHA-256 of the previous chain and the script's hash,
   seeded by the build, options and runtime. The cache entry for that chain
   (`unit-…-c<chain>.cwasm` and `.link`) is mapped and linked
   (`dynamic::link_script_unit`: check the store's state, place the data at
   the end of memory, make the names canonical, instantiate, join the code
   tables); on a miss, or if the state does not match, the script is
   compiled against the store (`dynamic::compile_script_unit`) and stored.
   A SyntaxError is kept and reported at the script's turn.
3. Run the scripts in document order: an external one through
   `PAGE_LINKED(entry)`, an inline one compiled at its turn through
   `PAGE_INLINE`. Then the event loop.

Linking before running keeps each link state a function of the scripts
alone: an inline script, compiled at load, comes after every external one
and changes nothing they depend on, and no script has run yet, so no map
has interned one of their names under a local key (the condition that
makes a dynamic unit's names unlinkable) and no key has become a run-time
name (docs/runtime-split.md, "Canonical names"), which the link record's
digest of the name table would not match. Data placed at the end of memory,
which grows by the unit's pages, makes the placement independent of the
data's size.

The link order is the reuse policy. A unit can be reused wherever the
scripts linked before it are the same: linking the largest script first
makes the biggest compile (`base.js`) independent of every other script on
the page, so every YouTube video page reuses it; a changed script
invalidates itself and the scripts linked after it, which are smaller.
Running order is unaffected.

This is not full relocation: a unit is cached for one link prefix, not for
any position. Full relocation would make the three facts link-time values,
reading them from imported globals, but the translator and its passes emit
them as constants in many forms (plain offsets, `(key << 5) | flags`
packed binding metadata, descriptor word addresses in `Function.builtin`,
offsets inside the units' name tables), so every emission site would have to
mark them. It remains the way to share a unit between pages whose larger
scripts differ.

The YouTube watch page again (shim, `scheduler.js`, `network.js`,
`spf.js` and `base.js` external; `inline0.js`–`inline2.js` inline), on
trunk `3662c9d` (giant-function splitting and Wasmtime's inliner patch,
which brought the compile peak down from about 11 to about 2 GiB):

| Visit | Total from process start | Linking | Anonymous memory after |
| --- | ---: | ---: | ---: |
| first (compiles all five units) | 87.4 s, 2.13 GiB peak | 78.1 s | 243 MiB |
| cached | 0.90–0.96 s | 69–71 ms | 103–106 MiB |
| cached, external scripts only | 0.27 s | 119 ms | 26 MiB |
| another page sharing `base.js` (shim, `base.js`, `webcomponents-sd.js`) | 2.09 s | 1.97 s: `base.js` mapped, two scripts compiled | 100 MiB |
| `network.js` changed | 1.10 s | 0.99 s: `base.js` and `spf.js` mapped, three scripts compiled | 63 MiB |

(One series on a loaded host; the earlier series on the same machine had
the cached visit at 0.65 s.) As before, the inline scripts compiled at load
are most of a cached visit; without them the five cached units link in
about 70–120 ms (Wasmtime maps each unit's native code and instantiates
it; `base.js`'s is the largest) and the page's scripts run in about
0.1 s.

Two fixes came with it: a script unit's functions report their source text
again (Script-kind units showed CreateDynamicFunction's
`function anonymous(...)` wrapper, which also broke `toString` of functions
created by `$262.evalScript`), dynamic units export their table link
(`ferroscript.dynamic.link`) so a host can link a unit and run it later,
and a dynamic source that does not fit in the runtime's 35 KB scratch area
(an eval string, an inline script) is staged at the end of memory rather
than over whatever lies above the scratch area, which is where units' data
now goes (`$fs_scratch_end`, set by a program unit when it links). An
inline script's text is likewise written by the host at the end of memory.

## Lazy compilation

Goal: compile only a script's top level and the functions that run at
load, compile the rest on first call, and keep per-store memory bounded.

### Stubs

The top-level compile keeps every function's creation as it is (the
closure, its scope, `name`, `length`, `prototype`, its toString descriptor
and its kind-specific wrapper for generators and async functions), and
replaces only the body of a deferred function with a stub: the body's Wasm
function becomes a call `fs_lazy_enter(id, $parentScope, $this,
$arguments, $meta)`. On first entry the runtime asks the host to compile the
batch containing `id`, which appends the batch's real bodies to the code
table and records body `id`'s funcref in a per-store table; every later
entry, from any closure of that function, calls the compiled body directly.
The function object itself never changes, so identity, `===`, properties,
WeakMap keys and `toString` (it reads the same source range) are preserved,
and calls the optimizer turned into direct calls of the stub body still
reach the real one. (With `function_tables`, `Function.func` is a code-table
index and the stub's slot can be overwritten instead, removing the extra
call.)

What stays eager: the top level of each script, functions that contain
direct `eval` or `with` (and their enclosing functions' bindings, which are
opaque already), class constructors and field initializers in the first
version, and functions a profile says run at load.

### Free variables

Uncaptured bindings live in Wasm locals (`src/bindings.rs`), so the
top-level compile must know what each deferred body references. It records
every identifier a deferred body (including its nested functions) refers to
and treats them as captured by a child, so those bindings get Scope slots
with their names, as they would if the body were compiled. Over-approximating
(a name the body also declares itself) only captures a binding that did not
need it.

The deferred body is compiled later as a dynamic unit in its closure's scope
context, the way direct eval code is compiled against the caller's scope:
its own bindings are optimized as usual, and its free variables resolve
through the Scope chain by name. Name lookup in a Scope is a 512-entry cache
then a linear scan, too slow for `base.js`'s IIFE scope with thousands of
bindings, so each free-variable site keeps a cache of (hops, slot), checked
against the slot's key on use, and falls back to the full lookup on a miss.
Slot layouts are fixed per owning function, so the cache is exact unless an
enclosing scope can gain bindings at run time (sloppy direct eval, `with`),
in which case the site always looks up by name. A later step can compile the
body with the owning functions' slot layouts recorded by the top-level
compile, giving the same code as eager compilation.

### Batches

Each unit costs about 5 ms to compile and keeps about 50 KiB of Wasmtime
metadata for the store's life (`docs/runtime-split.md`), so per-function
units would cost `base.js` 14,000 × 50 KiB = 700 MiB. Deferred functions are
therefore compiled in batches: all deferred functions whose source lies in
one region of about 64 KB of function text, compiled together on the first
call to any of them. For `base.js`'s 1.4 MB of deferred text that is about
22 batches, at most about 1.1 MiB of unit overhead, and each batch's compile
peak is bounded by its size instead of the script's. A batch is instantiated
only when one of its functions is first called, so a page also does not pay
the instance, table and data costs of code that never runs.

The QuickJS run of a page's first visit knows which functions ran at load;
the background compiler can compile those eagerly with the top level and
put the rest in batches.

### With the cache

Batches are compiled by the background compiler too and stored under (script
hash, batch index, compiler build): a cached visit maps every batch and
instantiates each on first use, so it compiles nothing. That needs
relocatable units (above), since batches are linked into a store in call
order. Without them, deferred batches can only be compiled at run time and
not cached, which trades the visit's latency for its memory.

### Semantics

- **Identity, properties, closures**: unchanged objects and scopes (above).
- **`toString`**: the function's descriptor is created eagerly and keeps the
  source range; the batch's functions carry the same ranges.
- **Strictness**: a deferred body is compiled strict if its function was;
  `"use strict"` in the body applies as usual.
- **`this`, `arguments`, `new.target`, `super`**: passed to the body by the
  stub exactly as the call passed them, and read from the current function
  (home object) as compiled bodies already do.
- **Realms**: the body runs in its function's realm through the same call
  path (`fs_call_explicit` switches realms by the function, not the code).
- **Eval**: functions containing direct eval stay eager; a deferred body
  that an eval elsewhere could observe is unaffected, since eval sees
  bindings, not code. Syntax errors are found by the top-level parse, before
  anything runs, as now.
- **Debugging**: backtraces name the batch's functions as they would be
  named eagerly; the stub frame appears only on the first call.

## Next steps

1. Page units and linked script units: done (above).
2. Full relocation, if pages whose largest scripts differ should share
   units.
3. Inline scripts at load: they now dominate a cached visit (0.6 s and
   about 100 MiB for YouTube's three). Faster compilation of straight-line
   top-level code and data literals, and releasing the run-time compiler's
   memory after load, are the levers.
4. After the big-scripts lane's giant-function splitting: the stub, the
   free-variable capture analysis and batch compilation, then cached
   batches, linked like script units.
