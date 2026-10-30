# Regular expressions: the embedded engine

Ferroscript implements `RegExp`, regular expression literals and the
`Symbol.match`/`matchAll`/`replace`/`search`/`split` protocols with the
[`regress`](https://github.com/ridiculousfish/regress) ECMAScript engine
compiled to `wasm32-unknown-unknown` and statically linked into every program's
Wasm GC module. The output stays one self-contained module; no host import is
involved in matching.

## Why an embedded engine, and how it is linked

`regress` 0.12 is `no_std` + `alloc` capable and already validated Boa's regex
literals at compile time. It builds for `wasm32-unknown-unknown` unchanged:

```sh
rustup target add --toolchain 1.99.0 wasm32-unknown-unknown
scripts/build-regex-engine.sh   # writes src/regex_engine.wasm (~243 KB)
```

`crates/regex-engine` is a standalone workspace (its own `Cargo.lock`) whose
`cdylib` exports nine C-ABI functions over buffers in its own linear memory
(`lib.rs`). Its build uses `std` for the dlmalloc allocator, `panic = "abort"`,
LTO and `opt-level = "z"`; the module imports nothing. The prebuilt binary is
checked in so ordinary builds need no Wasm target.

Linking (`src/regex_engine.rs`) happens after the generated WAT is encoded:

- The runtime (`vendor/jawsm/src/wasm.rs`) declares a second, empty memory,
  `$fs_regex_memory`, exported as `fs-regex:memory`, and one stub per engine
  export, exported as `fs-regex:NAME`. The WAT therefore validates on its own;
  an unlinked module throws a TypeError on first use instead of matching.
- `link` appends the engine's types, functions, tables, globals, element and
  data segments, gives the engine the placeholder memory (multi-memory, which
  Wasmtime enables by default), replaces each stub's body with a direct call
  and drops the marker exports. Every section of the generated module is
  copied byte for byte; only the engine's ~157 KB of code is re-encoded with
  shifted function, type, table, global and memory indices (wasm-encoder's
  `Reencode`). This costs a few milliseconds per compile.
- Tarnik now prints `$memory` first so data segments and unlabeled memory
  instructions keep memory 0.
- The linker takes a list of engines. The Unicode normalizer behind
  `String.prototype.normalize` and `localeCompare` is linked the same way under
  the `fs-norm:` prefix with its own placeholder memory, and independently
  (docs/string-normalize.md).
- With the separately compiled runtime (docs/runtime-split.md) the engine
  is linked into the runtime unit, whose build goes through the same
  pipeline, and lives in its compiled, cached module. Script units only
  call the runtime's RegExp functions through their imports and declare
  neither the engine memory nor the stubs, so they carry none of the engine
  (`compile --link runtime print(1)`: 6,843 bytes against 6,671 without
  RegExp), and the Test262 linked executor does not append it per case.
  A literal's site global belongs to its unit; the runtime has no regex
  literals, so the names cannot collide (a collision would be a split error
  and fall back to a whole module).
- The REPL links its first cell and makes later cells import that cell's
  engine memory and stub functions, so every cell shares one engine. The
  allocation-counting benchmark and HTTP profiling paths, which encode WAT
  themselves, link too. Other hosts need multi-memory support (current
  Chrome and Firefox have it).

A host import backed by `regress` on Wasmtime was the fallback; it was not
needed, and it would have added a host crossing per match and left modules
dependent on the Ferroscript host.

## How strings cross

Strings are GC arrays of UTF-16 code units (`$String`) or code units in the
runtime's linear memory (`$StaticString`). They are copied into the engine's
buffers (`fs_regex_write_units`): patterns into the input buffer when
compiling, subjects into one of two subject buffers. A literal takes one
`memory.copy` between the memories; a GC string takes one store per unit,
since Wasm cannot copy a GC array to memory. The runtime remembers what each
subject buffer holds: the string (by reference), its flat units and the
range copied (a literal by static offset). A subject that one holds, the same
string or a slice of the same units, is matched there without a copy:
`fs_regex_exec` takes the buffer and the subject's first unit in it, and the
match sees only the slice, so anchors, word boundaries and lookbehind stop at
its ends. A subject neither holds is copied into the buffer not used last.
So global `exec` loops, `replace`, `split` and `matchAll` copy each subject
once; a tokenizer that matches its source with `lastIndex` between matches
against short strings keeps the source in one buffer (postcss tests
`css.charAt(next)` between `RE_WORD_END.test(css)` calls, and copied its
281 KB input once per word: 48% of its samples); and a lexer that consumes
its input with `slice()` or `substring()` (marked) matches every remaining
slice in place.

Matching tries every start position from `lastIndex` unless the regex is
sticky, or anchored: regress computes that a pattern can only match at the
input's start (`^` without `m` heading every alternative), but its UTF-16
executor disabled every start predicate, including that one, so a failing
`/^rule/` scanned the whole remaining input. `exec_into` now tries one
position for it. marked's lexer runs a list of anchored rules on the
remaining source per token: 90% fewer instructions per iteration.

| Workload, instructions per iteration | trunk 4c95a3f8 | two buffers, slices, anchored |
| --- | ---: | ---: |
| `tooling-postcss` | 27.7 G | 10.5 G (-62%) |
| `tooling-marked` | 32.9 G | 3.26 G (-90%) |
| `octane-regexp` | 6.11 G | 6.12 G (+0.2%) |

(`scripts/bench.py run` on the benchmark lane's workloads, `test262`-profile
CLI. The rebuilt engine's code differs from the checked-in build in layout,
since the build embeds its path; `octane-regexp`'s 0.2% is within that.) The engine writes capture
offsets as code-unit indices into a buffer that the runtime reads to build the
match array with substrings of the original string; no text is copied back.
Group names are converted once per compiled pattern.

Without `u` or `v` a pattern and its subject are sequences of code units, so
the engine is given unpaired code units and matches with `Ucs2Input`; with `u`
or `v` it combines surrogate pairs (`Utf16Input`).

## Lifetime and bounds

Wasm GC has no finalizers, so the engine cannot free a program when its
`RegExp` dies. Instead the engine keeps at most 64 compiled programs, reuses a
program for an identical (pattern, flags) pair, and evicts the least recently
used one. A `RegExp` keeps its source and flags in its record
(`$RegExpRecord`, in the object's value field); when its 64-bit handle was
evicted, `exec` recompiles from them. Engine buffers larger than 64 Ki code
units shrink again once a much smaller input follows. The subject cache keeps
one reference to the last subject string until another subject replaces it;
that is the price of copying a subject once across separate `exec` calls. Each regex literal site
caches its record in a global, so evaluating a literal allocates only the
object and its `lastIndex` property.

The Unicode tables are packed (`scripts/pack-regress-tables.py`, decoded by
`vendor/regress/src/packed.rs`): ranges as LEB128 gaps and lengths, emoji
sequences front-coded. A table is decoded into the engine heap the first time
a pattern uses it. RGI_Emoji, the union of six other emoji properties, is
decoded from them. This cut the engine's data from 309 KB to 85 KB.

## Semantics split

- The runtime (`vendor/jawsm/src/wasm.rs`, `fs_setup_regexp` and the
  `RegExp_*` builtins) implements the constructor, `RegExpInitialize`,
  `RegExpBuiltinExec` (including its `lastIndex` accesses), `RegExpExec`, the
  accessors, the `Symbol.*` methods with `GetSubstitution`, `RegExp.escape`,
  `%RegExpStringIteratorPrototype%`, `String.prototype.matchAll` and
  `RegExpCreate` for `String.prototype.match`/`search` with non-object
  patterns. It first lived in a JavaScript prelude, but every compile
  translated that prelude again: it cost 12.5% of the minimal program's
  compile instructions, against 4.4% for the same logic as runtime code.
- When `RegExpExec` cannot run guest code (a RegExp without an own `exec`
  whose prototype is `%RegExp.prototype%` with its original `exec` data
  property; `fs_regexp_exec_is_builtin`), whole loops run natively: global
  `@@replace` with a string replacement (including `GetSubstitution`) or the
  match collection before calling a replacement function, global `@@match`,
  `@@split` with a fresh `%RegExp%` splitter (one leftmost search per piece
  instead of a sticky attempt per position), and `test` without a match
  array. The empty-match step uses the observable flags string, and global
  loops require the internal `g` flag, as the specification's loops do. On a
  20,000-field string this took `split(/,/)` from 591 to 3 ms and a global
  string replace from 3.2 s (quadratic concatenation) to 4 ms.
- Patches to `regress` are listed in `vendor/regress/FERROSCRIPT.md`. The same
  vendored crate validates literals at compile time, so early errors and
  runtime compilation agree.

## Size and time cost

Measured on the minimal program `print(1);` (the fixed runtime every whole
module carries) against test262/trunk eadd5e2, and for units against the
separately compiled runtime's base 0e75683 (at eadd5e2, shipping-configuration
units fail to compile with "bitwise runtime fallthrough changed" and fall back
to whole modules, with and without this branch):

| | base | this branch | change |
| --- | ---: | ---: | ---: |
| `compile` output size (eadd5e2) | 1,374,327 B | 1,638,233 B | +263,906 B (+19.2%) |
| of which engine code / data | — | 156,555 / 85,294 B | |
| `compile`, instructions (eadd5e2) | 7.55 G | 7.77 G | +2.8% |
| `compile --link runtime` unit, warm cache (0e75683) | 6,671 B, 0.164 G | 6,843 B, 0.173 G | +172 B |
| Wasmtime compile + run of the whole `.wasm` (7abb055) | 4.49 s | 4.86 s | +0.37 s |

Instruction counts are deterministic (`perf stat -e instructions:u`);
wall-clock compile times on the shared host varied by ±30%. Before the
function-name index (0df3e00), tarnik formatted every function's name for
every call a pass inspected; the regex runtime's functions and calls added to
that quadratic cost (+9.0% of the minimal compile at 7abb055), which the
index removes.

The engine started at 515 KB. Packing the Unicode tables saved 208 KB of
data, decoding RGI_Emoji from the six emoji properties it is the union of
saved 16 KB more, and giving the generic parser one iterator type saved 22 KB
of code, and one backtracker for Unicode and code-unit patterns 11 KB more.
Its memory starts at 6 pages: a 256 KiB shadow stack (the parser
and IR passes recurse at most 256 levels; matching is iterative) and 85 KB of
data, which instantiation copies.

The output growth exceeds the 2% gate and needs explicit approval. Wasmtime
compiles the engine's ~400 functions eagerly for every program; lazy linking
(only for programs that can reach `RegExp`) would avoid that but cannot be
decided statically in general (`globalThis[name]`, `"x".match(s)`).
