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
scripts/build-regex-engine.sh   # writes src/regex_engine.wasm (~254 KB)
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
  copied byte for byte; only the engine's ~170 KB of code is re-encoded with
  shifted function, type, table, global and memory indices (wasm-encoder's
  `Reencode`). This costs a few milliseconds per compile.
- Tarnik now prints `$memory` first so data segments and unlabeled memory
  instructions keep memory 0.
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
runtime's linear memory (`$StaticString`). Both are copied into the engine's
buffers with one store per unit (`fs_regex_write_units`): patterns into the
input buffer when compiling, subjects into the subject buffer. The runtime
remembers the last subject (by reference, or by static offset) and skips the
copy when the same string is matched again, so global `exec` loops, `replace`,
`split` and `matchAll` copy each subject once. The engine writes capture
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

- `src/ecmascript/regexp.js` follows the specification for the constructor,
  `RegExpBuiltinExec`'s `lastIndex` handling, `RegExpExec`, the accessors,
  `Symbol.*` methods, `GetSubstitution`, `RegExp.escape`,
  `%RegExpStringIteratorPrototype%` and `String.prototype.matchAll`.
- The runtime does flag validation, compilation, `RegExpBuiltinExec`
  (including its `lastIndex` accesses) and match-array construction
  (`index`, `input`, `groups`, `indices`), and `RegExpCreate` for
  `String.prototype.match`/`search` with non-object patterns.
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

Measured on the minimal program `print(1);` (the fixed runtime every program
carries):

| | before | after | change |
| --- | ---: | ---: | ---: |
| Output size | 1,247,099 B | 1,593,101 B | +346,002 B (+27.7%) |
| of which engine code / data | — | 167,725 / 85,404 B | |
| of which runtime + prelude code | 496,222 B | 529,888 B | +33,666 B |
| `ferroscript compile` (CPU, noisy host) | 3.6–5.4 s | 4.2–5.8 s | within noise |
| Wasmtime compile + run of the `.wasm` | 3.19 s | 3.53 s | +0.34 s |

The engine started at 515 KB. Packing the Unicode tables saved 208 KB of
data, decoding RGI_Emoji from the six emoji properties it is the union of
saved 16 KB more, and giving the generic parser one iterator type saved 22 KB
of code. Its memory starts at 6 pages: a 256 KiB shadow stack (the parser
and IR passes recurse at most 256 levels; matching is iterative) and 85 KB of
data, which instantiation copies.

The output growth exceeds the 2% gate and needs explicit approval. Wasmtime
compiles the engine's ~410 functions eagerly for every program; lazy linking
(only for programs that can reach `RegExp`) would avoid that but cannot be
decided statically in general (`globalThis[name]`, `"x".match(s)`).
