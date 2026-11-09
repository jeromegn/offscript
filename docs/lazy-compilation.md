# Compiled-code cache and lazy compilation

Recovery note (2026-10-31): the implementation was ported onto `a0f159d9` in
`agent/recovery-lazy-compile`. Measurements below are historical results from
the preserved experiment, not measurements of the recovered implementation.
Current ownership rules, correctness checks, conformance coverage and paired
measurements are recorded in [lazy-recovery.md](lazy-recovery.md).
The initial recovery checkpoint failed Acorn steady parsing. The isolated
property-site ordering fix restores repeated parsing to within 0.72% of eager
instructions on that workload, while first-use compilation and peak memory
remain higher. The historical within-5% result below is not evidence for the
recovery. The final combined candidate passed the unchanged merge queue and
explicit lazy conformance checks at runtime checkpoint `bbee408b`; it remains
opt-in. See the new paired measurements and acceptance record above.

Status: the CLI and embedding APIs support cached page units, independently
linked classic-script units, and lazy initial and later-loaded scripts.
First-use batches can use host-owned native caches. The current embedding
contract is [Lazy independently linked scripts and adaptive grouping](#lazy-independently-linked-scripts-and-adaptive-grouping)
and [host-contract.md](host-contract.md#later-loaded-lazy-classic-scripts).
The earlier deployment simulations, cache descriptions and measurements below
are historical; their dated results precede the current linked-script API.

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
packed binding metadata, descriptor addresses,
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

Status: an opt-in experiment, for one JavaScript script run as a program
unit: `ferroscript run --lazy script.js`, `ferroscript compile --link
runtime --lazy` (for measuring the compile; the output needs the cached
descriptors below), and `units::compile_program_lazy` /
`host::run_lazy_program` for hosts. `FERROSCRIPT_LAZY=1` compiles every
program unit lazily that is compiled and run in the same process (the CLI's
`run`, the Test262 batch executor, the library's tests): a test
configuration. Pages, linked script units, modules and dynamic units stay
eager. The separate `FERROSCRIPT_LAZY_EVAL=1` native-only experiment can defer
eligible eval bodies; see [native-lazy-eval.md](native-lazy-eval.md). Code:
`src/lazy.rs` (selection, descriptors, the runtime's helpers,
the descriptor cache format), `vendor/jawsm/src/lazy.rs` (stubs, the batch
translator's entry), `units::compile_lazy_unit` (a batch),
`dynamic::compile_lazy` (the host side of a first call) and
`bindings::optimize_lazy` (free names). Tests: `lazy::tests` (a semantics
script, `src/lazy_semantics.js`, in both configurations, with 64 KB batches
and with every function in a batch of its own), the Test262 runs below, and
`tests/js` run both ways through the CLI.

### What is deferred

`lazy::select` reads the parsed scripts before translation and picks the
outermost functions that can be compiled from their own text later:
function declarations and expressions, arrows, and object literal and
class methods, getters and setters (not generators or async functions in
this version, nor class constructors and field initializers). A function
stays eager when

- it contains a direct `eval` or `with` anywhere, nested functions
  included: either can name any binding around it, which makes the binding
  optimizer keep every enclosing binding by name;
- it uses `super`, a private name of an enclosing class, or (an arrow)
  `new.target`, whose lowering depends on the class or function around it;
- it is called where it is created: `(function () {})()`, `!function
  () {}()`, `(() => {})()`, `(function () {}).call(...)`, and a function
  expression passed to one (UMD's factory);
- it is a method whose computed name contains `yield`, `await`, `super`,
  `new.target` or a private name (the name is part of the method's text);
- a profile says it ran at load (`FERROSCRIPT_LAZY_EAGER=<file>`, `line
  column` per function, from a `FERROSCRIPT_PROBE_FUNCTIONS` run by
  `scripts/lazy-eager-list.py`), or it is shorter than
  `FERROSCRIPT_LAZY_MIN_BYTES` (0 by default);
- or the translator finds it inside a context a batch cannot reproduce:
  an arrow capturing a derived constructor's `this` (base.js: 502), `with`,
  a field initializer or static block, eval code, modules, type hints
  (`jawsm::lazy`, `lazy_candidate`).

Functions nested in a deferred one are compiled with it. Each deferred
function records its free names: every identifier in its parameters and
body, nested functions included, less its parameters and (without
parameter expressions) its own `var` and lexical declarations, and less the
names the script binds nowhere below its top level, which resolve globally
(docs/global-reads.md); `arguments` only for an arrow that uses it.
Selection takes 66 ms of base.js's 5 s compile.

### Stubs and healing

`translate_function_body` emits the function's creation sequence as it
would (closure, scope, `name`, `length`, `prototype`, the source descriptor
for `toString`, the arrow's bound `this` and home object) and replaces its
body with a stub that calls the runtime's `fs_lazy_enter(scope, this,
arguments, meta, current_function, id, code)`. The function object never
changes, so identity, properties, WeakMap keys and `toString` are as eager.

The stub reads `$current_function`, which makes it observe the call
protocol (docs/call-protocol.md), so its closures are never marked plain:
every call of a closure that still has the stub's code runs the protocol,
which sets `$current_function` to that closure. `fs_lazy_enter` gets the
real body (compiling its batch on the first call of any function in it),
then *heals* the closure: if its code is still the stub's (`code`, patched
into the stub once code indices are final), the closure takes the body's
code index and, when the body is plain, the plain mark. Later calls of that
closure go straight to the body, with or without the protocol as eager code
would; another closure of the same function heals on its own first call.
The body comes from the batch as a `Function` created with the ordinary
creation sequence, so the batch's call-protocol pass marks it plain (and
makes it count its own calls and convert a sloppy receiver) exactly when
eager compilation would have; a plain body's own count would count the
stub's protocol call twice, so `fs_lazy_enter` gives that level back
(docs/stack-overflow.md: `tests/js/stack-overflow-*` and
`call-protocol-direct-calls` measure the same depths). Without code tables
(the unoptimized configuration) there are no plain marks; the stub passes
-1 and every call goes stub, `fs_lazy_enter`, body.

What a healed call does not get: direct calls (`fs_direct_target`) from the
top-level unit to a deferred function, and inlining across the unit
boundary. Calls within a batch (to its own nested functions, and a
deferred function's recursion once its closure has healed) get them as
eager code does.

### Free names and slots

Uncaptured bindings live in Wasm locals (`src/bindings.rs`) and captured
ones at fixed slots (`src/environments.rs`), so the unit that creates a
deferred function must keep what its body will name, where it will look.
`bindings::optimize_lazy` takes each stub's free names as the stub's own
uses, as if the body were there: the enclosing functions keep those
bindings in Scope storage at fixed slots, with their keys. After the
analysis it reports, for each stub and name, `resolve_outer` from the
stub's `$parentScope`: a slot (`depth`, `slot`, the binding's flags and
TDZ, whether the environment's entries are fixed) or a name lookup starting
`depth` environments up. A batch hands the same table to its binding
optimizer for the real body (`Function::lazy_outer`, read by `resolve_outer`
when a walk reaches the body), so the body and the functions nested in it
read free names from the same slots, with the same checks, as eager
compilation would. Keys are the canonical names' offsets, which the batch's
names resolve to (`store_names`). base.js has 19,950 free names over its
11,470 deferred functions, all placed in slots.

### Batches

Deferred functions are grouped in source order, about 64 KB of text per
batch (`FERROSCRIPT_LAZY_BATCH_BYTES`). The first call of any function in
a batch compiles the batch as a dynamic unit against the running store
(`dynamic::compile_lazy` on the host, `units::compile_lazy_unit`): each
function's text, read from the registered script text, wrapped as `(…)` or
`({…})` and parsed with its context's strictness, then translated by
`translate_lazy_body` with its strictness, its nested-name set (its own
names and its free names; a function declared at the script's top level
reads its own name globally, as there), the script's `undefined` constant,
its place in the script for the descriptors of the functions nested in it
(`FunctionSources::fragment`), and a template-site key of its own. The
unit's top level creates a `Function` for each body and installs it
(`fs_lazy_install`); the unit runs a program unit's late passes too
(function splitting, cleanup, landing pads, so plain bodies count their
calls). It is compiled with Wasmtime's quick tier, as code a program waits
for is (`FERROSCRIPT_LAZY_TIER=full` for the full one).

### Descriptors and the cache

A lazily compiled unit's descriptors (`lazy::Program`): per function its
script, byte range and UTF-16 start, kind, strictness, flags, batch and the
range of its free names; per free name its key and an 8-byte placement.
base.js: 738 KB for 11,361 functions. They are registered in the process
under a key (SHA-256 of the unit format version, the options, the lazy
configuration and the sources), which the unit stores in `$fs_lazy_key`
when it links; a store's first batch compile looks the program up there
(the registry keeps the last 256 programs registered, and a store keeps its
own), or in the private cache. `run --lazy` keeps the top-level unit's
native code and the descriptors (`unit-…-L<key>.lazy`) in the private
cache: a later visit maps both, compiles nothing before the program runs,
and compiles each batch when one of its functions is first called. Batches
themselves are not cached.

### Semantics

- **Identity, properties, closures, `toString`**: the creation sequence is
  unchanged; nested functions in a batch report ranges of the original
  script.
- **Strictness, `this`, `arguments`, `new.target`**: the body is translated
  with its context's strictness and gets the call's arguments as the stub
  got them; a sloppy body converts its receiver where the protocol or its
  own prologue would; an arrow's `arguments` is a free name.
- **Bindings**: the same slots, TDZ checks and const errors as eager code;
  names the script binds below its top level are looked up where eager
  code would look, the others globally.
- **Call depth**: one level per call on every path (above).
- **Realms**: the body runs in its function's realm through the same call
  path; a batch's code is realm-independent.
- **Syntax errors**: the whole script is parsed and checked before anything
  runs, as before; a batch only parses text that parsed already.
- **Template objects, regular expressions**: one template object per site
  (per store), a new RegExp per evaluation.
- **Failure**: a batch that cannot be compiled (a name a map interned under
  a local key, docs/runtime-split.md, or a bug) throws a TypeError at the
  call ("Lazy compilation of this function failed"); `FERROSCRIPT_LAZY_STATS=1`
  reports the reason.

Two bugs this found on trunk: a concise arrow body ending in a regular
expression or a template with substitutions had its text cut short for
`toString` (`a => /x/` printed `a => /`); fixed in the vendored parser
(`vendor/boa-parser/FERROSCRIPT.md`, `tests/js/function-tostring-concise-arrows.js`).
And dynamic units (eval, `Function`) never run the landing-pad pass, so a
plain function they create does not count its calls: unbounded recursion in
eval code traps with "call stack exhausted" instead of throwing a
RangeError (`eval("function f(n){return f(n+1)} f(0)")`). Batches run the
pass; eval units still do not (not changed here).

### Results

Release builds of this branch (`--lazy` against the same binary eager),
shared host under load (Test262 runs alongside), Wasmtime on 8 CPUs
(`taskset -c 20-27`). Instructions are `perf stat -e instructions:u` of the
whole process and repeat within 0.1%; times and peaks are one run each, so
read them as indicative. Scripts are run after the DOM shim
(`cat dom-shim.js X.js`), as above; webcomponents-sd.js stops partway with
the same error eager and lazy. "Profile" defers everything but the
functions a `FERROSCRIPT_PROBE_FUNCTIONS` run saw run at load.

First visit (cold: nothing cached; our compiler, then Wasmtime, then the
top level, which compiles batches as their functions are first called):

| Script | Mode | Ours | Wasmtime | Top level | Load done | Peak RSS | Instructions | Batches at load |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| base.js | eager | 13.8 s | 7.9 s | 0.35 s | 22.1 s | 1,195 MiB | 272 G | — |
| | lazy | 5.7 s | 2.3 s | 5.8 s | 13.8 s | 762 MiB | 171 G | 12 of 29, max 653 ms |
| | profile | 6.4 s | 2.4 s | 0.02 s | 8.8 s | 728 MiB | 104 G | 0 |
| webcomponents-sd.js | eager | 360 ms | 235 ms | 4 ms | 603 ms | 192 MiB | 6.61 G | — |
| | lazy | 66 ms | 145 ms | 307 ms | 520 ms | 167 MiB | 6.20 G | 1 of 2 |
| | profile | 97 ms | 157 ms | 3 ms | 260 ms | 123 MiB | 2.03 G | 0 |
| spf.js | eager | 157 ms | 148 ms | 2 ms | 310 ms | 151 MiB | 4.78 G | — |
| | lazy | 63 ms | 106 ms | 213 ms | 385 ms | 144 MiB | 4.65 G | 1 of 1 |
| | profile | 74 ms | 129 ms | 3 ms | 210 ms | 111 MiB | 1.45 G | 0 |
| network.js | eager | 97 ms | 79 ms | 3 ms | 186 ms | 115 MiB | 2.05 G | — |
| | lazy | 34 ms | 51 ms | 105 ms | 194 ms | 112 MiB | 2.09 G | 1 of 1 |
| | profile | 41 ms | 50 ms | 3 ms | 97 ms | 92 MiB | 0.85 G | 0 |

base.js's unit shrinks from 11.5 MB of Wasm and 66.5 MB of native code to
5.1 MB and 26.3 MB (profile). What the compiler still does for it is the
1.24 MB top-level wrapper and the 1,353 class bodies in it (constructors
stay eager), 0.8 MB of text, at the rate eager compilation has (about 100 k
instructions per byte of source, ours and Wasmtime's together).

Batch size, base.js without a profile (cold; batches compiled before the
top level finishes):

| Batch | Batches at load | Their compile | Longest | Instructions |
| ---: | ---: | ---: | ---: | ---: |
| 4 KB | 54 | 2.43 s | 111 ms | 128 G |
| 16 KB | 31 | 2.56 s | 157 ms | 150 G |
| 64 KB | 12 | 4.07 s | 440 ms | 172 G |
| 256 KB | 6 | 7.53 s | 1,501 ms | 229 G |

A 4 KB batch costs about 13 ms of our compile and 8 ms of Wasmtime's
(146 KB of quick-tier native code); the functions that run at load are
spread over the whole script, so without a profile small batches compile
less of what never runs.

Cached visit (the unit's native code mapped; lazy also maps its
descriptors and compiles batches as functions are first called; median of
three runs after a first one):

| Script | Mode | Load done | Instructions | Anonymous at end | Peak RSS | Batches |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| base.js | eager | 30–48 ms | 312 M | 17.1 MiB | 56 MiB | — |
| | lazy | 4.7–5.4 s | 69.0 G | 193–200 MiB | 270 MiB | 12, every visit |
| | profile | 43–47 ms | 288 M | 15.8 MiB | 50–59 MiB | 0 |
| spf.js | eager | 7–8 ms | 54.0 M | 4.3 MiB | 26 MiB | — |
| | lazy | 227–280 ms | 3.47 G | 83–86 MiB | 135 MiB | 1 |
| | profile | 8 ms | 53.4 M | 4.3 MiB | 25 MiB | 0 |
| network.js | eager | 6–11 ms | 52.9 M | 4.2 MiB | 25 MiB | — |
| | lazy | 125–137 ms | 1.46 G | 53–55 MiB | 103 MiB | 1 |
| | profile | 8 ms | 52.5 M | 4.2 MiB | 24 MiB | 0 |

Per page (`FERROSCRIPT_LOAD_PAGES=8`, cached, base.js): each further store
costs 8.8 MiB of anonymous memory eager and 7.45 MiB with the profile
(file-backed native code 55 against 41 MiB, shared), and about 26 ms either
way. A lazy store without a profile pays its batches again: 3.2 s and about
30 MiB per page.

Tooling workloads (`scripts/bench.py` scripts, cached top-level unit,
instructions; "per iteration" is (N=4 − N=1) / 3, "first" is N=1 − N=0
and includes the batches compiled during it):

| Workload | Mode | Load (N=0) | First iteration | Per iteration | Batches |
| --- | --- | ---: | ---: | ---: | ---: |
| acorn | eager | 0.28 G | 19.4 G | 10.75 G | — |
| | lazy | 3.49 G | 21.0 G | 10.89 G | 2 at load, 3 in all |
| | profile | 0.27 G | 23.4 G | 10.18 G | 0 at load, 3 |
| babel-parser | eager | 0.11 G | 35.1 G | 23.26 G | — |
| | lazy | 4.47 G | 42.9 G | 22.27 G | 2 at load, 6 |
| | profile | 0.10 G | 47.5 G | 22.71 G | 0 at load, 6 |

Their first visits (cold, N=0) drop as the YouTube scripts' do: acorn
from 9.14 G instructions eager to 4.31 G with the profile, babel-parser
from 18.3 G to 4.41 G (its compile from 781 ms of ours and 504 ms of
Wasmtime's to 239 and 136 ms).

The quick tier costs nothing measurable there: with the full tier
(`FERROSCRIPT_LAZY_TIER=full`) acorn's iteration is 10.85 G and
babel-parser's 22.24 G, while its batches take 30–60% longer to compile.
Wall times on the loaded host moved by up to 2x between runs of the same
binary; instructions did not.

tooling-typescript-transpile (9.2 MB) shows what lazy compilation does not
touch: our compile drops from 12.4 s to 4.0 s, but Wasmtime's compile of
the top-level unit, one CPU busy on a giant function, took 361 s eager and
559 s lazy (about 5 T instructions either way; the big-scripts lane's
problem), and a cached lazy visit compiled 45 of 71 batches in its first
iteration (34.7 s, the longest 10.2 s, again one giant function).

### Test262

The recovered combined candidate's forced-lazy selection matched all 22,946
trunk statuses, including 40 inherited nonpasses, and recorded 32,327 runtime
batch compilations. Its ordinary-mode merge-queue checks also passed. These
are new recovery results, not inferred historical validation. A forced-lazy
run uses the normal batched
executor's `execute_units` path, with actual lazy statistics checked. Its
whole-batch fallback can be eager. A one-case out-of-process compile disables
forced lazy compilation, so `--batch-size 1` is not lazy coverage. Exact
reports and coverage limitations belong in [lazy-recovery.md](lazy-recovery.md).

### Where lazy compilation wins, and what it costs

- **The first visit of a library script, with a profile**: base.js's
  background compile drops from 22 s, 1.2 GiB peak and 272 G instructions
  to 8.8 s, 0.73 GiB and 104 G; the smaller libraries' by 50–70% of their
  instructions. A first visit runs on QuickJS-NG, which knows which
  functions ran at load: that profile is free in the deployment model.
- **A cached visit, with a profile**: the same latency, 8% fewer
  instructions for base.js's top level, 1.3 MiB less anonymous memory per
  store and 14 MiB less native code mapped. The simulation above, on an
  older trunk that started at 19.0 MiB, measured 13.4 MiB; the 15.8 MiB
  here include the 0.7 MB of descriptors, and each deferred function keeps
  its closure, code-table entry and creation code, as eager ones do.
- **Without a profile it loses on every cached visit**: whatever the top
  level calls is compiled at load on every visit, in every store (base.js:
  12 batches, 4.7–5.4 s, about 190 MiB of compiler memory). Smaller
  batches help (4 KB: 2.4 s) but do not fix it. Batches must be cached, or
  chosen by a profile, before lazy compilation can be the default.
- **Code that runs most of its functions** (the tooling workloads): the
  compile moves into the first iteration and costs about what it saved at
  load (babel-parser: 9.8 G fewer instructions before the top level runs,
  7.8 G more in the first iteration); steady-state instructions are within
  5% (lower in both measured cases).
- **Costs**: deferred functions lose direct calls from the unit that
  creates them; a stub's closures pay the protocol on their first call;
  0.7 MB of descriptors for base.js in the host; each batch is a Wasmtime
  module (tens of KiB of metadata per store) and our compiler's runtime view
  (about 30 MiB on the compiler thread) must exist in a process that
  compiles batches.

### What caching batches would need

A batch's unit depends on the store's link state as any dynamic unit does:
its data placement (the arena), the code tables' length and the canonical
names, all embedded as constants, and its install code names lazy ids.
Batches are compiled in call order, which differs between visits, so a
cached batch cannot assume the state it was compiled in. Options:

1. **Relocatable batch units** (the full relocation above, for batches
   only): data addressed from an imported base, code-table indices from an
   imported base, names resolved at link time. Batches are the easy case
   for it: they create no global declarations, and every name they use is
   either one of the program unit's (canonical at a fixed offset once the
   program unit is linked, so constant across visits) or new.
2. **Batches that need no link state**: compile each batch against the
   program unit's own link state only (data in a region reserved per
   batch, table slots reserved per batch at the program unit's link, names
   limited to the program unit's and the batch's own, made canonical when
   the batch links), so a batch's native code is valid in any store that
   linked the same program unit. That needs the reservations in the
   program unit (a table range and a data range per batch, sized at
   compile time) and a store-independent way to add the batch's new names.
3. **Profile-chosen eager sets** (what this experiment measures): the
   background compile, which has the first visit's profile, compiles the
   load-time functions eagerly and caches only the top-level unit; batches
   are compiled at run time only for code the profile did not see.

The background compiler can produce every batch ahead of time either way;
the cache entry would be (program key, batch index, compiler build,
engine), mapped and instantiated on first use as script units are now.

## Next steps

1. Page units and linked script units: done (above).
2. Full relocation, if pages whose largest scripts differ should share
   units.
3. Inline scripts at load: they now dominate a cached visit (0.6 s and
   about 100 MiB for YouTube's three). Faster compilation of straight-line
   top-level code and data literals, and releasing the run-time compiler's
   memory after load, are the levers.
4. Lazy compilation (experiment above): to make it the default, a
   profile-chosen eager set from the first visit's QuickJS run (the host
   passes the start positions of the functions that ran) and, for code the
   profile did not see, cached batches ("What caching batches would
   need"). Then: deferral inside batches (a deferred function's own nested
   functions, so a 248 KB UMD factory like acorn's or a webpack module
   table is not one batch), generators, async functions and class
   constructors, linked script units and pages, and direct calls from the
   creating unit to a healed closure's code.

## Lazy independently linked scripts and adaptive grouping

Later-loaded classic scripts now have a lazy counterpart of the eager
snapshot/compile/link APIs. `embedding::snapshot_independent_lazy_script_unit`
(or source-only `LazyScriptSnapshot::independent`),
`compile_lazy_script_snapshot`, and `link_lazy_script_unit` retain the ordinary
script declaration/realm semantics and bind each script's lazy namespace at
link time. `LazyScriptUnit::link_metadata`/`restore` transport descriptors with
native artifacts, requiring the exact source when restoring. Absolute live
snapshots use `snapshot_lazy_script_unit`; `compile_lazy_script_unit` is their
convenience compile. See [the host example](host-contract.md#later-loaded-lazy-classic-scripts)
for Bowser's exact call sequence, worker/cache keys, promotion, layout records,
and retention rules.

The store now owns ordered lazy-ID ranges for its linked scripts in addition
to the original program. Shared trampoline descriptors get their store-local
IDs written directly into the newly placed data; nonshared stubs import an
immutable ID base. Free-name metadata is rebound to the same canonical names
as generated operands. The body directory and an existing final partial page
can grow without losing installed bodies. Descriptor blobs are private raw
data, so loading identical text twice cannot overwrite the first script's IDs
or intern the binary descriptor blob as a property name. All ordinary calls
still heal to their installed body, preserving the existing steady call path.

The default retains source-order byte grouping. Opt-in adaptive grouping targets
64 source-order batches per large deferred script,
with a 128-KiB adaptive cap and the caller's byte target as a lower bound.
Scripts below 256 KiB of deferred source keep their original grouping. This
bounds fragmentation from a 1-KiB browser policy without introducing a large
fixed batch for tiny units. Hosts can select `BatchPolicy::SourceOrder` for the
previous policy or supply different adaptive targets/caps. A very large body
cannot be subdivided here. Larger batches can compile unused neighbors; the
performance tradeoff must include total compilation, first-use stalls and
resident code, not only compile count. No background work queue or speculative
idle compiler is introduced.

`BatchPolicy::Profiled { hot_bytes: 32768 }` with `LazyOptions::batch_profile`
groups the functions covered by a prior `EagerProfile` separately from unseen
functions. Loaded code shares larger batches; unseen code retains the small
byte target. It is source-bound, script-indexed, and works on both initial and
linked units, without promoting translation into initial preparation. Hosts
can learn these hints with the existing opt-in promotion recorder, merge them,
and bound them. Missing/mismatching hints use the general source-order path.
The measurements below distinguish this trained policy from cold adaptive
source-order grouping. The latter reduced compile count but increased player
CPU and latency, so it is kept explicit rather than imposed on cold visits.

The release replay tool is `examples/lazy_linked.rs`, driven by
`scripts/bench-lazy-linked.py`. It uses actual embedding snapshots, restored
link metadata, fresh Stores, a 1,024-entry/128-MiB host-owned native cache,
separate preparation/first-statement/first-use clocks, uncapped CPU counters,
and ordered complete classic scripts from `prepare-independent-corpus.py`.
`--probe` separately runs the existing exact first-call instrumentation and
records source spans, order and lexical enclosure; it changes code and is
excluded from timing comparisons. The inert DOM shim cannot establish live
YouTube startup, event-dispatch, layout, network or playback behavior.

Compatibility note: the existing eager independent snapshot still reports its
live Store's placement for diagnostics. The new lazy worker cache material
excludes that placement and the live name digest for independent snapshots;
source-only and live independent snapshots have the same executable identity.
