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
scripts/build-regex-engine.sh   # writes src/regex_engine.wasm (~347 KB)
scripts/build-regex-engine.sh --names   # the same code with a name section, for profiling
```

The build is reproducible: it remaps the source paths that panic locations
embed (the checkout, Cargo's registry, rust-src) and bypasses any
`RUSTC_WRAPPER`, so a rebuild of an unchanged tree is byte-identical in any
worktree. `--names` keeps wasm-ld's name section (+44 KB) and is otherwise
byte-identical in code and data, so profiles of a CLI built with it name the
engine's functions (`try_at_pos`, `fs_regex_exec`, ...) instead of
`wasm[0]::function[N]` and the indices match the shipped engine. Do not
commit a `--names` build. `vendor/regress`'s Bowser work budget
(`find_with_limit`) is behind its own default feature, `budget`, which the
engine leaves off: it checked the budget at every backtracker step.

`crates/regex-engine` is a standalone workspace (its own `Cargo.lock`) whose
`cdylib` exports nine C-ABI functions over buffers in its own linear memory
(`lib.rs`). Its build uses `std` for the dlmalloc allocator, `panic = "abort"`,
LTO and `opt-level = 3` (below); the module imports nothing. The prebuilt binary is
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
compiling, subjects into one of four subject buffers. A literal takes one
`memory.copy` between the memories; a GC string takes one store per unit,
since Wasm cannot copy a GC array to memory. The runtime remembers what each
subject buffer holds: the string (by reference), its flat units and the
range copied (a literal by static offset). A subject that one holds, the same
string or a slice of the same units, is matched there without a copy:
`fs_regex_exec` takes the buffer and the subject's first unit in it, and the
match sees only the slice, so anchors, word boundaries and lookbehind stop at
its ends. A subject none holds replaces the buffer of lowest priority under
GreedyDual-Size: a buffer's priority is the clock when it was last used plus
the cost of copying it again (its length plus 64), and the clock advances to
each evicted priority. A long source therefore survives any number of short
strings matched between its matches, yet ages out once unused. So global
`exec` loops, `replace`, `split` and `matchAll` copy each subject once; a
tokenizer that matches its source with `lastIndex` between matches against
short strings keeps the source (postcss tests `css.charAt(next)` between
`RE_WORD_END.test(css)` calls, and copied its 281 KB input once per word: 48%
of its samples); a lexer that consumes its input with `slice()` or
`substring()` (marked) matches every remaining slice in place; and marked's
list tokenizer, which matches the remaining document (`itemRegex.exec(src)`)
between tests of each line, its tab-expanded copy and other short strings,
no longer recopies the document per line (with two buffers and
least-recently-used replacement, the third string evicted it:
`fs_regex_write_units` was 18% of marked's samples).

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
since the build embeds its path; `octane-regexp`'s 0.2% is within that.)

The byte-oriented start predicates (literal prefixes, first-byte sets) cannot
apply to UTF-16, so the executor still entered the backtracker at every
position of an unanchored search. Each compiled program now carries a start
predicate over code units (`vendor/regress/src/unitpredicate.rs`), computed
from the IR as a FIRST set: assertions and lookarounds consume nothing, a
nullable node lets the next one contribute, alternatives join (walked in a
loop: the IR chains alternatives to the right, and recursing per alternative
overflowed the engine's 256 KiB stack at about 2,000 of them), and a run of
literal characters (with zero-width assertions between them) extends a
literal prefix. A match must begin with that literal (up to 16 units, found
four units at a time) or with a unit of that set (a bitmap below 256, ranges
above); a pattern that can match the empty string anywhere has no
predicate. Where a node can be empty is tracked as a set: only at the
input's start (behind `^`), only at its end (before `$`; both without the m
flag) or anywhere, and so is what the matches that can only begin at the
start begin with. `/^\s*|\s*$/` can then only match at the start, at the
end or at a whitespace unit, and `(?:^|,)x` looks for `,` elsewhere and
tests only the first unit at the start (trimming a 130 KB string 20 times:
1,348 M instructions before, 384 M after). In Unicode mode a candidate at a
trail surrogate whose lead is in the searched range is not a code point
boundary and is skipped. The predicate is only a necessary condition: the
backtracker still decides each candidate, at the positions the old loop
would have visited.

The backtracker itself allocated on every `exec`: its three vectors, and two
more per lookaround evaluation (the saved groups and a fresh backtrack stack).
The engine now keeps the vectors between executions (`ExecScratch`; a vector
that grew beyond 16 Ki entries is freed instead), and a lookaround saves its
groups on a reusable stack and backstops its backtracking with an `Exhausted`
entry on the shared stack. Other changes in the matcher: a run of two or more
literal characters that are each one code unit (no surrogates in Unicode
mode) is one `Units` instruction, compared as a slice in either direction; a
bracket keeps a bitmap of the code points below 256 (inversion applied) so
the common case does not binary-search its intervals; and the backtrack
stack's push is inlined, since the size-optimized build (`opt-level = "z"`, used then)
otherwise called `Vec::push` for every alternative and capture (6-9% of the
samples).

With the four subject buffers, the RegExp protector and the faster range
appends below, against trunk b14156e7 (release CLIs, `scripts/bench.py run
--references none --reps 3`, user-space instructions per iteration, which
repeat to within 0.01%):

| Workload | trunk b14156e7 | this change | |
| --- | ---: | ---: | ---: |
| `octane-regexp` | 5.035 G | 2.529 G | -49.8% |
| `tooling-marked` | 1.888 G | 1.012 G | -46.4% |
| `app-templating` | 1.124 G | 0.884 G | -21.4% |
| `app-text` | 2.367 G | 1.989 G | -16.0% |
| `tooling-postcss` | 2.665 G | 2.534 G | -4.9% |

Step by step on `octane-regexp` / `tooling-marked` / `app-text`: the start
predicates 5.035 / 1.888 / 2.367 G to 3.934 / 1.743 / 2.059 G; reused
vectors and allocation-free lookarounds to 3.803 / 1.598 / 2.021 G; the
1,024-program cache and the inlined push to 3.499 / 1.516 / 1.994 G (the
`Units` instruction and the bracket bitmap changed little: they mostly run
after the predicate has found the candidate); four subject buffers and the
range appends to 2.935 / 1.039 / 2.005 G; the protector to 2.529 / 1.012 /
1.989 G.

The engine is built at `opt-level` 3 rather than `"z"`. Each level, on the
workloads that use RegExp (release CLIs, user-space instructions per
iteration, `scripts/bench.py run`; the engine alone changed):

| Workload | `"z"` | `"s"` | 2 | 3 |
| --- | ---: | ---: | ---: | ---: |
| `octane-regexp` | 2.530 G | 2.413 G (-4.7%) | 2.362 G (-6.6%) | 2.315 G (-8.5%) |
| `tooling-marked` | 0.980 G | 0.937 G (-4.4%) | 0.923 G (-5.9%) | 0.877 G (-10.6%) |
| `app-text` | 1.256 G | 1.213 G (-3.5%) | 1.187 G (-5.5%) | 1.174 G (-6.6%) |
| `app-templating` | 0.649 G | 0.642 G (-1.1%) | 0.635 G (-2.1%) | 0.634 G (-2.2%) |
| `tooling-postcss` | 2.097 G | 2.091 G (-0.3%) | 2.086 G (-0.5%) | 2.085 G (-0.6%) |
| engine Wasm | 252,629 B | 271,746 B | 331,085 B | 344,278 B |
| engine native code (`.cwasm`) | 671,680 B | 665,920 B | 770,048 B | 814,352 B |

Summed over the five workloads, level 3 saves 0.428 G instructions per
iteration for 91.6 KB of Wasm (4.7 M per KB), level 2 0.319 G for 78.5 KB
(4.1 M per KB); `"s"` saves the most per byte (11.3 M per KB) but less in
total. Only programs that use RegExp carry the engine: whole modules link it
only when reachable, and the runtime loads it on first use
(docs/lazy-engines.md).

The parser chained a pattern's alternatives to the right, `Alt(a, Alt(b,
...))`, and the IR passes (walker, optimizer, emitter, the tree's drop)
recurse once per level: about 50,000 loop-free alternatives exhausted the
call stack (Node handles 200,000). A disjunction of more than 64
alternatives is now a balanced tree of chains of at most 64. Ordered
alternation is associative, so the same alternatives are tried in the same
order and with the same number of backtrack entries, and patterns of up to
64 alternatives are unchanged; 200,000 alternatives make a tree 76 levels
deep. Nested groups that each end in a long alternation still multiply
depth, so every disjunction's tree is measured as it is parsed (without
recursion) and one deeper than 1,536 levels is a SyntaxError ("too deeply
nested"), dismantled without recursion; this keeps every tree, including
one dropped on a later syntax error, far from the stack's limits. At
`opt-level` 3, the deepest accepted trees pass with a 512 KiB Wasm stack
(Bowser's) and the engine's 256 KiB shadow stack, which overflowed at about
5,000 levels (`tests/js/regexp-deep-alternation.js`).

The engine writes capture
offsets as code-unit indices into a buffer that the runtime reads to build the
match array with substrings of the original string; no text is copied back.
Group names are converted once per compiled pattern.

Without `u` or `v` a pattern and its subject are sequences of code units, so
the engine is given unpaired code units and matches with `Ucs2Input`; with `u`
or `v` it combines surrogate pairs (`Utf16Input`).

## Lifetime and bounds

Wasm GC has no finalizers, so the engine cannot free a program when its
`RegExp` dies. Instead the engine keeps at most 1,024 compiled programs and
at most 2 MiB of them (program, pattern and entry, by
`Regex::program_size`), reuses a program for an identical (pattern, flags)
pair (compared by hash first), and evicts the least recently used ones. It
kept 64 before: Octane's RegExp benchmark and marked's lexer cycle through
more patterns than that, so every pass recompiled them (4% of Octane's
instructions). A `RegExp` keeps its source and flags in its record
(`$RegExpRecord`, in the object's value field); when its 64-bit handle was
evicted, `exec` recompiles from them. Engine buffers larger than 64 Ki code
units shrink again once a much smaller input follows. The subject cache keeps
a reference to the string in each of its four buffers until another subject
replaces it; that is the price of copying a subject once across separate
`exec` calls. The backtracker's reused vectors are freed when they grew
beyond 16 Ki entries. Each regex literal site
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
- `@@replace` and `@@match` read `Get(R, "flags")`, which calls the `flags`
  getter and, through it, eight flag getters: 14% of Octane's RegExp
  benchmark. A protector (`fs_regexp_protect`, as for promises) pins the
  cells of `%RegExp.prototype%`'s `exec`, `flags` and flag getters: each
  must still be at its index in the prototype's entries with its original
  value, flags and getter function. For a plain RegExp (its only own
  property is `lastIndex`, its prototype the intrinsic) whose prototype is
  intact, the read is unobservable and `fs_regexp_fast_bits` returns the
  record's flag bits instead; any change to those properties, an own
  property, or a subclass takes the specification's path. Under the same
  condition a non-global `@@replace` runs one `RegExpBuiltinExec` (with its
  `lastIndex` read) and substitutes or calls the replacement function from
  the engine's captures, without building and reading back a match array,
  and the check also answers `fs_regexp_exec_is_builtin`.
- The protector also pins %RegExp.prototype%'s `@@match`, `@@matchAll`,
  `@@replace`, `@@search` and `@@split` methods (symbol-keyed cells: the
  entry object at its index in the map's symbol entries, its Property and
  the original function), its `constructor` data property and %RegExp%'s
  `@@species` getter (`fs_regexp_protect_symbols`).
  `String.prototype.{match,matchAll,replace,replaceAll,search,split}` call
  the builtin directly (`fs_regexp_dispatches`) when the argument is a
  RegExp without symbol-keyed own properties whose prototype is
  %RegExp.prototype% with that method's cell intact, instead of a symbol
  lookup through the prototype and a generic call with an arguments array;
  `matchAll` and `replaceAll` also take IsRegExp and the g flag from the
  record. For a RegExp with fast bits, `@@split` and `@@matchAll` skip
  SpeciesConstructor, `Get(R, "flags")` and the Construct when none can run
  guest code (`fs_regexp_species_unobservable`: `constructor` and `@@species`
  intact, and `@@match`, which IsRegExp reads in the constructor, intact):
  split runs its native loop on R's own program and creates no splitter
  (only if converting the limit, which runs after the splitter would exist,
  broke the protector is one materialized, with R's source and flags plus
  `y`, as the specification's would be), and matchAll's matcher shares R's
  record. `@@search` of such a RegExp with a writable `lastIndex` runs one
  match from 0 and returns its index: the specification's sets of
  `lastIndex` restore it, its exec starts at 0, and no match array is built.
- `RegExpBuiltinExec` reads and writes `lastIndex` through its Property
  cell: it is a nonconfigurable own data property that RegExpAlloc defines
  first, so it is normally entry 0 of the RegExp's dictionary map (any
  other layout is looked up). A Number converts with ToLength without
  allocating, and storing +0 over +0 is skipped. The match array's `index`,
  `input` and `groups` go straight into the array's compact property slots,
  and subjects are copied into the engine two units per 32-bit store.
- Appending a range of a two-byte string to a one-byte result (replace,
  split pieces) classified it with a call per unit; it now reads the range
  of the array directly, and only the range of a literal rather than the
  whole literal.
- Patches to `regress` are listed in `vendor/regress/FERROSCRIPT.md`. The same
  vendored crate validates literals at compile time, so early errors and
  runtime compilation agree.

## This round: protocol fast paths, opt-level 3, anchors

Against trunk 741bf41b (release CLIs, `scripts/bench.py run --engines ferro
--references none --reps 2`, user-space instructions per iteration; the
reference is the checked-in engine, the steps cumulative):

| Workload | 741bf41b | lastIndex cell, protocol fast paths, pair stores | engine at `opt-level` 3 | anchors (final) |
| --- | ---: | ---: | ---: | ---: |
| `octane-regexp` | 2.530 G | 2.362 G (-6.7%) | 2.147 G (-15.2%) | 2.127 G (-15.9%) |
| `tooling-marked` | 0.980 G | 0.940 G (-4.1%) | 0.837 G (-14.6%) | 0.837 G (-14.6%) |
| `app-text` | 1.256 G | 1.169 G (-7.0%) | 1.087 G (-13.5%) | 1.088 G (-13.4%) |
| `app-templating` | 0.649 G | 0.612 G (-5.7%) | 0.597 G (-8.0%) | 0.598 G (-7.9%) |
| `tooling-postcss` | 2.097 G | 2.079 G (-0.9%) | 2.067 G (-1.4%) | 2.067 G (-1.4%) |

The runtime changes alone, step by step on `octane-regexp`: the lastIndex
cell and the protocol fast paths 2.530 to 2.374 G, the paired subject stores
to 2.362 G. The deep-alternation change (above) is in the `opt-level` 3
column, not measured on its own: it changes only disjunctions of more than
64 alternatives and adds one depth walk per disjunction when compiling.

Sizes: the engine grew from 252,629 to 350,163 bytes (code 165,519 to
265,504) and its native code from 671,680 to 833,672 bytes; a whole module
that links it (`console.log(/a+/.exec("baa")[0])`) from 1,189,621 to
1,290,630 bytes. The runtime additions grow the minimal whole program from
943,291 to 947,074 bytes (+0.4%). In `scripts/perf-gate.py` (against 741bf41b,
CPUs 14 and 15) every Zoo workload's instructions stay within 0.01%, while
the five whose whole modules link the engine (raytrace, richards,
navier-stokes, deltablue, crypto: reachability cannot rule RegExp out) grow
by 101,008 bytes (+6.9-7.4%), the approved cost of `opt-level` 3, which needs
the merge's `--size-budget`; splay and the minimal program grow by 0.4%.

Test262 at this branch's head, against the recorded trunk statuses: the
stratified sample (559 variants) and `built-ins/RegExp`,
`built-ins/String/prototype/{match,matchAll,replace,replaceAll,search,split}`
and `annexB/built-ins/RegExp` (4,504 variants) all pass, in the shipping
configuration and without the optional passes.

Tried and not kept:

- SIMD scans (`simd128`): eight-unit compares for a unit or a literal's first
  two units, and 16 units at a time against a set's bitmap (nibble tables
  and swizzles). Long scans got cheaper (a set over 2,000 CSV lines -40%, a
  one-unit literal -20%), but `octane-regexp` grew by 2.4% with the whole
  engine built for `simd128`, by 3.4% with only the scans built for it (as
  `#[target_feature]` functions, which cannot be inlined into the scalar
  caller), and by 5.4% with SIMD only for scans of 32 or more units. Its
  subjects are short, and the extra code in the candidate loop cost more
  than the scans saved. Wasmtime and Bowser enable SIMD by default, so this
  could return as a measured change to the loop's structure.
- A required unit: a literal character every match contains (`@` of
  `/[\w.]+@[\w.]+/`), searched for before the candidates, so that no
  attempt starts after its last occurrence. It bounds pathological scans,
  but cost 4.3% on `octane-regexp` and 1.3-2% on `app-text` and
  `tooling-marked`, whose subjects mostly contain it.

The engine build is reproducible within a worktree (two clean rebuilds give
identical bytes), but not across worktree paths: the same sources built at
this worktree and at the integrator's give different code layout (the path
of the out-of-workspace `vendor/regress` dependency enters Cargo's metadata
hash, which orders the LTO output). Instruction counts did not change with
the layout (measured to 0.01%), so a merge conflict on `src/regex_engine.wasm`
is resolved by rebuilding it.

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
The start predicates, scratch reuse, `Units`, bracket bitmaps and larger
cache grew it from 242,865 to 252,629 bytes (code 156,584 to 165,519), and
`opt-level` 3 to 347,068 bytes (code 262,429).
Its memory starts at 6 pages: a 256 KiB shadow stack (the parser
recurses at most 256 levels and the IR passes at most 1,536, above;
matching is iterative) and 85 KB of
data, which instantiation copies.

The output growth exceeds the 2% gate and needs explicit approval. Wasmtime
compiles the engine's ~400 functions eagerly for every program; lazy linking
(only for programs that can reach `RegExp`) would avoid that but cannot be
decided statically in general (`globalThis[name]`, `"x".match(s)`).

## Round: matching inside the engine (agent/regex-engine)

All numbers are user-space `instructions:u` (`perf stat`, CPU 14), release
CLIs built in this worktree (`scripts/agent-cargo.sh rustc --release --bin
ferroscript`), native `run`, one cache directory per workload and binary
filled by one untimed run. Workloads are N minus 0 iterations of
`scripts/bench.py`'s assembly; micro-loops are `(count(N) - count(0)) / N`
for a loop `for (i < n) { BODY }` (`target/re-bench/micro.py` in the
worktree; node is v26.13.0 `--jitless`, QuickJS is quickjs-ng-bowser).
"Base" is the checked-in engine at b531db91 (main c5799739's engine); "head"
is 84ca9705. Counts of one binary on one file repeat exactly (spread 0).

### Where the time went (base)

Profiles (`FERROSCRIPT_PERF_MAP=1 perf record -e instructions:u`, an engine
built with `--names`; per-instruction attribution by disassembling the
cached engine `.cwasm` at the sampled addresses):

- `octane-regexp`: 59% of samples in the engine, 44% in `try_at_pos`. A
  census of its RegExp calls under node found the cause: one pattern,
  `/(^|[^\\])\"\\\/Qngr\((-?[0-9]+)\)\\\/\"/g`, replaced over 2,257-unit
  JSON strings 7,020 times. Its first unit can be anything but `\`, so the
  first-unit predicate admitted every position and the backtracker ran
  about ten instructions (Alt, `^`, capture, class, capture, `"`, restores)
  per position: 1.18 M instructions per replace against node's 21 K, about
  8.3 G of the workload's 15.1 G.
- Inside `try_at_pos` (octane, base): 31% the function's entry and the
  instruction dispatch (a 44-way jump table on a 20-byte `Insn`, with the
  instruction pointer and the backtrack stack's fields in spill slots), 16%
  `BeginCaptureGroup` (a 20-byte backtrack entry per group), 9% `Alt`,
  18% the backtrack dispatch, 6% restoring capture groups.
- Compilation is not a cost: programs are cached per (pattern, flags) for
  the engine's life (1,024 programs, 2 MiB), so each pattern compiles once.
- Per call, `fs_regex_exec` sets up the matcher (moving the four scratch
  vectors in and out, sizing the loop and group vectors) and the export's
  `state()` was an out-of-line call (2.1% of octane's samples).
- `app-text`: long subjects; per-candidate cost dominates (`\s{2,}` enters
  the backtracker at every single space, `(\w+)@` at every word character).
- `tooling-acorn`: the keyword test `/^(?:break|case|...)$/` walks 36
  alternatives, each pushing a backtrack entry and failing on its first unit.
- Code generation: the engine is LTO, `opt-level` 3, with bulk-memory and
  sign-ext (the wasm32 target's defaults); simd128 was tried in an earlier
  round (above). Literal scans compared four units per step but bounds-checked
  each unit.

### Changes

| Commit | Change |
| --- | --- |
| 03d7b916 | `EnterLoop` saves the loop's data on the backtrack stack (a correctness fix, below), with `tests/js/regexp-differential.js` |
| 48d488f4 | Lookahead start predicate: units at offsets 0-7 of every match away from the input's start; scan for the rarest, check the rest |
| 612d1508 | No `{:?}` of an instruction in an `unreachable!`: drops `Insn`'s Debug code |
| 3ba862ab | Only loops inside another loop save their data on entry |
| b7dfbe69 | `state()`'s common path inlined |
| 84ca9705 | `Alt` guards: skip a primary branch whose first unit cannot match |

The lookahead (`unitpredicate::look`) computes, per IR node, the minimum and
maximum length in units and, for each offset below 8, the set of units the
node's matches longer than that offset have there: concatenation shifts the
second node's sets by each possible length of the first, alternation joins,
loops unroll up to 8 iterations (a loop whose body can be empty gives up),
`^` without m makes a path impossible (only the start is exempt, and the
start is tested by `first`), lookarounds, word boundaries and `$` are
zero-width, backreferences and string sets are unconstrained. A predicate
becomes `UnitKind::Ahead` when the rarest offset's set is rarer than the
first-unit set, or as rare with other offsets to check. For the Octane
pattern above it scans for the `"` at offset 1. Selecting it only when
sharper matters: an extra branch in the candidate loop of the other kinds
changed the code Cranelift produced for them (+2-18% on literal and set
scans), so the lookahead is a variant of the existing kind, its scan is out
of line, and `find_unit` reads four units with one unaligned load.

### Results

Workloads, G instructions, N minus 0:

| Workload | base | head 84ca9705 | change |
| --- | ---: | ---: | ---: |
| `octane-regexp` | 15.109 | 8.366 | -44.6% |
| `tooling-marked` | 1.328 | 1.316 | -1.0% |
| `app-text` | 9.456 | 8.467 | -10.5% |
| `tooling-source-map` | 11.897 | 11.893 | -0.04% |
| `app-templating` | 10.544 | 10.417 | -1.2% |
| `tooling-acorn` | 10.528 | 10.368 | -1.5% |
| `zoo-richards` (no RegExp) | 7.8098 | 7.8097 | 0.0% |
| `zoo-navier-stokes` (no RegExp) | 8.6129 | 8.6129 | 0.0% |

Peak RssAnon of `octane-regexp` (5 ms samples of `/proc`, max of 3): 15.5
MiB at base and at head. Engine Wasm 350,163 -> 316,095 bytes; its native
code (`runtime-engine-regex-*.cwasm`) 829,192 -> 691,208 bytes.

Micro-loops, instructions per operation:

| Pattern (operation) | base | head | node --jitless | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| Octane URL `(((\w+):\/\/)...)?...` exec, 11 groups | 9,366 | 9,359 | 2,617 | 16,291 |
| Octane `(^\|[^\\])"\\\/Qngr...` replace, 2,257 units | 1,179,121 | 115,963 | 21,173 | 856,509 |
| `/^ba/` test, fails | 3,262 | 3,224 | 1,284 | 2,529 |
| `/=/` exec, 64 units | 3,623 | 3,579 | 798 | 5,379 |
| `/\s+/g` replace | 10,791 | 10,725 | 4,803 | 28,128 |
| `/^\s*(\S*(\s+\S+)*)\s*$/` replace | 8,304 | 8,219 | 6,273 | 18,555 |
| `/[a-z']+/g` exec loop, 400 words | 1,400,927 | 1,377,068 | 962,511 | 1,617,836 |
| sticky lexer `/\s+\|([A-Za-z_$][\w$]*)\|.../y`, one line | 115,870 | 114,126 | 62,387 | 179,970 |
| `/[&<>"']/g` replace | 9,504 | 9,413 | 4,275 | 26,359 |
| `/\B(?=(\d{3})+(?!\d))/g` replace | 17,378 | 17,381 | 8,131 | 28,091 |
| source-map URL test | 4,482 | 4,454 | 1,525 | 4,094 |
| acorn keywords `/^(?:break\|...)$/` test | 7,348 | 4,944 | 1,564 | 7,489 |
| marked link `/^!?\[((?!\s*\])...)\]/` exec, fails | 1,753 | 1,713 | 1,120 | 13,744 |
| `/\?[\w\W]*(a\|b\|c)=([^&?#]*)/i` exec | 9,737 | 9,901 | 4,499 | 15,979 |
| `/\*\*(.+?)\*\*/g` replace | 17,647 | 17,559 | 8,489 | 36,216 |
| `/^(`+)([^`]\|[^`][\s\S]*?[^`])\1(?!`)/` exec | 10,971 | 10,973 | 8,610 | 11,530 |
| `/^~~?(?:((?!~)[\p{P}\p{S}])\|[^\s~])/u` exec | 3,534 | 3,474 | 2,105 | 4,010 |
| `/(a+)+b/` on 18 a's (catastrophic) | 289.7 M | 289.7 M | 196.3 M | 172.8 M |
| `/foo\d/` test, 100 K units, no match | 694,556 | 706,034 | 563,530 | 19,013,915 |
| 12 groups exec | 6,434 | 6,471 | 3,056 | 14,472 |
| `/(\w+)@([\w.]+\.\w+)/g` replace, 3,000 words | 10,057,524 | 4,042,521 | 7,241,394 | 10,784,313 |

app-text's patterns on its 189 K-unit document (per operation, M; node's
are rough: three iterations against its start-up variance of a few M):

| Pattern | base | head | node --jitless | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| `/[a-z']+/g` exec loop | 99.4 | 97.7 | 59.6 | 117.9 |
| `/(\w+)@([\w.]+\.\w+)/g` replace | 109.6 | 55.5 | 83.2 | 118.5 |
| `/(?<y>\d{4})-(?<m>\d\d)-(?<d>\d\d)/g` exec loop | 10.4 | 5.4 | 11.6 | 52.4 |
| `/[\w.]+@[\w.]+/g` replace | 91.4 | 79.6 | 70.9 | 100.6 |
| `/\b(\d{4})-(\d\d)-(\d\d)\b/g` replace | 9.0 | 4.6 | 13.5 | 46.3 |
| `/\s{2,}/g` replace | 13.1 | 8.8 | 2.4 | 43.9 |
| `/\s+/` split | 60.4 | 59.8 | 43.3 | 309.5 |

What is left is mostly the cost per call and per candidate: the runtime's
glue (the subject copy, `fs_regex_write_units` and `fs_regex_load_subject`,
18% of octane's samples at head; the protector checks; the match array),
the matcher's setup in `fs_regex_exec`, and the backtracker's step cost.

### The runaway (a pre-existing bug, fixed in 03d7b916)

`/(?:(?:a*){2}){2}x/.test("a")` never finished: `EnterLoop` reset the inner
loop's iteration count without saving it, and the outer loop's second
iteration re-entered the inner loop while backtrack entries of the first
entry were still on the stack, so backtracking replayed the inner loop
forever, pushing entries. Upstream regress 0.12.0 from crates.io does the
same natively (unbounded growth; a native probe reached 49 GB before the
kernel killed it). Inside Ferroscript the engine's memory is a wasm32
linear memory without a declared maximum, so it is bounded only by the
4 GiB address space: the backtrack stack grew to about 3.3 GB of RssAnon,
then dlmalloc failed, the engine aborted (`panic = "abort"`), and the
program ended with an uncaught `unreachable` trap; a `try` in the script
does not catch it. A page in Bowser could do the same. With the fix the
test returns false; the differential corpus also had a wrong result from
the same bug (a pattern of nested loops that node matched and the engine
did not). A hostile pattern can still take exponential time (`(a+)+b`,
like every backtracking engine) but no longer grows memory without bound
in this way; nothing caps the engine's memory below 4 GiB.

### Differential test

`tests/js/regexp-differential.js` generates, from a fixed seed, 1,600
patterns (characters, classes with ranges and escapes, `\p{...}`, v-mode
set operations and `\q{...}`, anchors, word boundaries, capturing, named and
non-capturing groups, modifiers, lookahead and lookbehind, backreferences by
number and name, greedy and lazy quantifiers) with 22 flag combinations
(including `d`, `g`, `y`, `u`, `v`), and runs 3,967 pattern/subject cases
plus 11 fixed ones through exec (from 0 and from a random `lastIndex`, in a
loop for g and y), test, match, matchAll, replace (string and function),
split and search. Its stdout is node v26's; each line hashes 100 patterns.
Set `VERBOSE = true` to print every case and diff against node. Head
passes; base fails two blocks (the runaway and a wrong match). The
generator leaves out divergences that exist at base and are not this
round's: U+017F and U+212A under the i flag, `\-` outside a class with u or
v (accepted, a SyntaxError in node), `\P{...}` with v and i (u semantics),
and surrogate pairs with v (node advances by code units there).

The upstream regress test suite (`regress-0.12.0/tests` from Cargo's
registry) runs natively against `vendor/regress` from a scratch crate
(`target/re-bench/regress-tests` in the worktree: a `Cargo.toml` depending
on `../../../vendor/regress` with features `std`, `utf16`, `backend-pikevm`,
the registry's tests copied in, and its `match_utf16` also running an
`exec_utf16` loop that must find the same matches), `scripts/cargo.sh test
--release --offline --manifest-path ...`: 503 tests pass and 4 fail at base
and at head alike (`run_regexp_unicode_escape` and three RGI emoji
versions, from the vendored changes and tables).

### A different matching strategy

At head the engine is about a third of `octane-regexp`'s samples (it was
59%) and much less of the other workloads; the step cost of the backtracker
is a fraction of that, the rest being per-call setup and candidate search.
A DFA or Pike VM for patterns without backreferences and lookarounds would
make long scans linear and cheaper per unit, but most calls in these
workloads match short subjects or fail within a few units, so the estimate
is 5-10% of `octane-regexp` and `app-text` and little elsewhere, for a new
executor of several thousand lines (capture extraction needs a second pass
or tagged transitions) and 100 KB or more of engine code. A better return
is in the interface (below).

### What the runtime side could use (follow-up for the built-ins agent)

- Matching in place: the copy of each new subject into the engine is 18% of
  octane's samples. An export that matches a slice of the runtime's linear
  memory (a `$StaticString` or a flat copy the runtime already keeps) would
  avoid it, but the engine reads only its own memory; with multi-memory the
  engine cannot address the runtime's memory without being relinked to it,
  so the practical form is the runtime writing subjects once per string (as
  the subject buffers already do) and reusing them across calls.
- A batched global entry (`exec_all` writing every match's offsets for a
  global replace, match or split into the capture buffer, until it fills)
  would pay the export's lookup and the matcher's setup once per string
  instead of once per match; it changes no observable behaviour when the
  runtime already runs those loops natively (`fs_regexp_exec_is_builtin`).

## Bounds, batched global loops and subject copies (agent/regex-engine, round 2)

Measured against 907178f0 ("main": main 77ad11da plus the previous round
and built-ins round 6) and this branch's head 44e7ec76, as in the previous
round: release CLIs built in this worktree, `instructions:u` on CPU 14,
native `run`, N minus 0, one warmed cache directory per workload and
binary. Every hostile or generated-input run below ran inside
`systemd-run --user --scope -p MemoryMax=2G` (8G for builds and workloads).

### Bounds

- **What is limited.** The engine's heap: every allocation goes through a
  counting global allocator (`crates/regex-engine/lib.rs`, `Budget`) that
  refuses beyond a budget of live bytes, 1 GiB by default. Within it, the
  backtrack stack: 32 MiB by default (1.6 M entries of 20 bytes; V8 allows
  its own 64 MiB of 4-byte entries). Wasm memory never shrinks, so the
  budget also bounds the memory's high-water mark, up to dlmalloc's
  fragmentation.
- **How it is configured.** `fs_regex_set_limits(memory, backtrack)` (bytes;
  0 keeps a limit). A host that loads the engine on first use
  (`src/engines.rs`, the runtime-split path the CLI and Bowser use) calls it
  after instantiation with `FERROSCRIPT_REGEX_MEMORY_LIMIT` and
  `FERROSCRIPT_REGEX_BACKTRACK_LIMIT` when set (`regex_engine::embedder_limits`).
  A whole module that links the engine statically uses the defaults.
- **What happens when it trips.** The backtrack stack grows with
  `try_reserve_exact` (`grow_bt`). When it would pass its limit or the budget
  refuses, it drops its entries, keeps one `Exhausted` at the bottom (with
  room for the push in progress), and sets a static flag; backtracking stops
  at once, the attempt runs forward to its end, and the executor, which
  checks the flag after each attempt, abandons the execution
  (`exec_utf16_with` returns None). `fs_regex_exec` returns -2 and the
  runtime throws a **RangeError, "Maximum call stack size exceeded"**: V8
  throws exactly that when a match exhausts its backtrack stack
  (`/^(a)*c/.test("a".repeat(5e6))` under node 26, with and without
  `--jitless`), and code that guards against deep recursion with
  `instanceof RangeError` handles both. QuickJS-NG has no bound: the same
  test with 4·10⁷ units grew until the 4 GiB cap killed it. The subject and
  pattern buffers are reserved fallibly too; a refused one (a subject the
  budget cannot hold) also throws the RangeError. No allocation is left
  behind: the scratch vectors are emptied, and one that grew past 16 Ki
  entries is freed, so the next call starts afresh. Compiling a pattern
  still allocates infallibly; its memory is linear in the pattern.
- **Memory after a failure.** One overflow on a 5 MB subject (`^(a)*c`)
  peaks at 120 MB RssAnon against 34 MB for the same script without the
  match: the stack doubles to its limit (the 16 and 32 MiB blocks are both
  live while it moves), and the subject's copy is 10 MB. The engine's
  memory stays at that high-water mark, but its allocator reuses it: 16
  overflows in a row peak at the same 120 MB (before this change one
  overflow of this shape reached 900 MB, and the runaway pattern of the
  last round 3.3 GB). In ordinary use the high-water mark is the largest
  backtrack stack and the four subject buffers (each the largest subject it
  held, shrunk when a much smaller one replaces it). A long-lived page that
  once matched a huge subject keeps that memory in the engine's linear
  memory (reused by later matches), and the subject cache keeps up to four
  strings alive until other subjects replace them.
- **Time.** Exponential patterns (`(a+)+b`) still take exponential time and
  allocate nothing. Fuel and epoch interruption, which Wasmtime compiles
  into every function and loop of the module, reach into the engine's
  loops: `ferroscript run --fuel 2e9` on `/(a+)+b/.test("a".repeat(40))`
  traps inside the engine's functions ("all fuel consumed"), and Bowser's
  configuration enables epoch interruption, so a host deadline stops a
  runaway match (as an uncatchable trap). A step budget inside the engine
  was measured, not enabled: a counter decremented on every backtrack (the
  cheapest place that bounds exponential work) costs octane-regexp +0.19%,
  app-text +0.62%, tooling-marked +3.3% and tooling-acorn +0.03%.
- **Cost on the ordinary path.** Measurable but small: +13 to +20
  instructions per single exec (micro-loops), +0.3-0.6% of octane-regexp
  before the batching below. It comes from code generation, not from the
  checks: the overflow flag is one load per attempt, and moving the checks
  around (a stack-bottom marker, the flag, a check only at the end) gave the
  same counts; keeping the allocator's methods out of line shrinks the
  engine by 21 KB (dlmalloc is no longer inlined at every allocation).

### Batched global loops

`fs_regex_exec_all(handle, buffer, base, units, start, flags, max)`
(`Regex::exec_utf16_all`) runs a global loop inside the engine with the
executor set up once and writes up to `max` (the runtime asks for 256)
matches' offsets, a stride of `2 * (groups + 1)` each, into the capture
buffer; `flags` are sticky, advance by code point past an empty match, and
`@@split`'s loop. The runtime's native loops use it: `@@replace` with a
string replacement (`fs_regexp_replace_global`), with a function
(`fs_regexp_replace_global_function`, which collects every match's bounds
before the first call, as the specification's loop does), the collected
match arrays (`fs_regexp_collect_global`), `@@match`
(`fs_regexp_match_global`) and `@@split` (`fs_regexp_split`). These loops
only run when no guest code can run between matches: exec is the builtin
and the RegExp protector holds (`fs_regexp_exec_is_builtin`,
`fs_regexp_fast_bits`), as the previous round established; a patched exec,
an own property, a `Symbol.*` override, a subclass or a non-builtin flags
getter takes the specification's per-match path unchanged. `lastIndex` is
written once, as before. A replacer function runs only after every match
is found, so it cannot observe or change the matching. `matchAll`'s
iterator stays lazy (one exec per `next`), since user code runs between
steps.

Inlining had to be managed: with two callers LLVM stopped inlining the
matcher's setup and the candidate search into `fs_regex_exec`, which cost
single execs 60-100 instructions and long scans 2-5%. The batched entry
has its own always-inlined `exec_into_batch`; `with_scratch`,
`into_scratch`, `may_start_at` and `next_candidate` are always inlined.

### Subject copies

The copy of each new subject into the engine (`fs_regex_write_units`, 12.8%
of octane-regexp's samples at the batched head) is inherent: simulating the
subject cache on octane's calls under node, 256 buffers instead of four
would copy only 13% fewer units, since most subjects are distinct strings.
The copy itself spent half of each two-unit step on the loop; it now
stores four units per step (octane -0.75%). A buffer that holds a short
slice of a long string (the backing array more than four times the slice
plus 64 Ki units) keeps the whole backing array alive; at most one buffer
now holds such a slice and it is replaced first, so the cache keeps alive
at most one backing array beyond its own copies, while matching the same
slice again still finds it. A loop of 30 global replaces, splits and
matches over distinct 1 MB subjects peaks at 66.9 MB RssAnon at main and
at head.

The ten-cell protector check (`fs_regexp_prototype_intact`, 3.9% of
octane's samples) runs once per `replace`/`match`/`split` call, not per
match, so batching did not change it; a cheaper sound check needs the
property writes to invalidate it, which this round did not take on.

### Results

Workloads, G instructions:

| Workload | main 907178f0 | bounds 844af8a0 | head 44e7ec76 | head vs main |
| --- | ---: | ---: | ---: | ---: |
| `octane-regexp` | 8.3685 | 8.4194 | 8.1070 | -3.1% |
| `app-text` | 8.3896 | 8.4257 | 8.1317 | -3.1% |
| `app-templating` | 10.2162 | 10.2423 | 10.1653 | -0.5% |
| `tooling-marked` | 1.2688 | 1.2698 | 1.2719 | +0.25% |
| `tooling-source-map` | 10.6566 | | 10.6885 | +0.30% |
| `tooling-acorn` | 10.0743 | | 10.0880 | +0.14% |
| `zoo-richards` (no RegExp) | 7.8314 | | 7.8314 | 0.0% |
| `zoo-navier-stokes` (no RegExp) | 8.6130 | | 8.6130 | 0.0% |

Peak RssAnon of octane-regexp: 15.5 MiB at main and at head. Engine Wasm
316,095 -> 300,561 bytes; engine native code (`.cwasm`) 691,208 -> 691,936;
runtime `.cwasm` 12,256,432 -> 12,270,512 bytes.

Micro-loops, instructions per operation (node --jitless and QuickJS from
the previous round, or measured now for the last five):

| Pattern (operation) | main | head | node --jitless | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| `/\s+/g` replace | 10,726 | 9,400 | 4,803 | 28,128 |
| `/[&<>"']/g` replace, string | 9,414 | 8,110 | 4,275 | 26,359 |
| `/[&<>"']/g` replace, function, 3 matches | 12,348 | 10,829 | 7,301 | 33,414 |
| `/[&<>"']/g` replace, function, no match | 4,228 | 4,302 | 2,135 | 12,530 |
| `/\B(?=(\d{3})+(?!\d))/g` replace | 17,382 | 16,645 | 8,131 | 28,091 |
| `/\*\*(.+?)\*\*/g` replace | 17,560 | 16,774 | 8,489 | 36,216 |
| `/\w+/g` match | 10,221 | 8,429 | 5,219 | 22,764 |
| `/\s*,\s*/` split | 12,256 | 10,465 | 7,046 | 40,502 |
| Octane JSON replace, 2,257 units | 115,863 | 115,999 | 21,173 | 856,509 |
| Octane URL exec, 11 groups | 9,362 | 9,427 | 2,617 | 16,291 |
| `/^ba/` test | 1,916 | 1,964 | 1,284 | 2,529 |
| `/=/` exec | 3,582 | 3,638 | 798 | 5,379 |
| `/[a-z']+/g` exec loop (lastIndex) | 1,378,594 | 1,405,003 | 962,511 | 1,617,836 |
| sticky lexer | 114,216 | 115,730 | 62,387 | 179,970 |
| acorn keywords test | 3,636 | 3,688 | 1,564 | 7,489 |
| `/(\w+)@([\w.]+\.\w+)/g` replace, 3,000 words | 4,042,497 | 4,018,756 | 7,241,394 | 10,784,313 |

On app-text's 189 K-unit document (M per operation): `\s+` split 59.8 ->
45.3, `\b(\w)(\w*)\b` replace with a function 20.3 -> 18.0, `\s{2,}`
replace 8.8 -> 8.5, `[\w.]+@[\w.]+` replace 79.6 -> 79.6, the `[a-z']+`
exec loop 97.8 -> 99.8.

Single execs (`exec`, `test`, the lastIndex loops of lexers) cost 1-2%
more than at main: the bounds' code generation (above) and what remains of
the inlining effects. Global replace, match and split, and every long
scan, cost less.

### Tests

- `tests/js/regexp-limits.js`: the hostile patterns (a captured star, a
  lookahead in a loop, global replace, split, match and a sticky exec over
  10⁶ units) throw the RangeError; the engine is usable after each, after 20
  in a row, and on modest inputs; the patterns of the previous round's
  runaway return node's results. Its expected output is Ferroscript's: node
  does not overflow on most of these (its stack holds more entries) and its
  global replace over 10⁶ units is quadratic (it did not finish in 300 s).
- `tests/js/regexp-differential.js` gains 3,000 cases of nested
  quantifiers over bodies that can match empty, two and three levels with
  captures, alternation and tails (the shape of the runaway; three
  unbounded levels are left out, being exponential in node as well): 6,978
  cases in all, identical to node v26.

## Lazy compilation of constructed RegExps (start-up round 2)

A RegExp now compiles its program on its first run, not when it is created.
Its creation still reports every SyntaxError, with the same messages.

- **Validation.** `fs_regex_validate(units, flags)` is a new engine export.
  It runs only the parse that `fs_regex_compile` starts with
  (`regress::backends::try_parse`), and that parse produces the only errors
  compilation can report. It returns 0 for an invalid pattern, with the
  identical message in the output buffer.
  - For a valid pattern it returns -1, or the handle of the pattern's
    program when the engine has one already. That handle comes from a
    validated pattern whose program is still cached; the 1024 program slots
    are not scanned.
- **Parsed patterns.** The last 32 validated patterns keep their parse tree,
  as a closure that optimizes and emits it. The first `fs_regex_compile` of
  such a pattern finishes it without parsing again, and the entry then keeps
  the program's handle.
  - Repeating `new RegExp(p)` for one pattern validates once.
  - The tree counts against the engine's memory budget, like any other
    allocation.
- **Runtime records.** `fs_regexp_record` serves the constructor,
  `RegExp(re, flags)`, `compile()` and RegExpCreate. It checks the flags,
  validates the pattern, and keeps handle 0 unless the engine already has a
  program for it.
  - Handle 0 takes the path that tier-0 literals already used: the engine
    answers -1 for it, as for an evicted program, and `fs_regexp_materialize`
    compiles the pattern and describes its groups.
  - The match path has no new test.
- **Literals.**
  - Native-compiled literals now also validate, and compile on first use.
    Their record is shared per site, as before.
  - Tier-0 literals were already lazy. They were validated by oxc's parser,
    not by the engine, so a pattern that oxc accepts and regress rejects
    would throw on first use instead of at parse time. 26 edge cases agree
    under node, native and tiered runs: modifiers, `v`-mode sets and
    strings, property escapes, duplicate named groups, Annex B forms.

Measurements, instructions per operation, before and after:

| Case | Before | After |
|---|---:|---:|
| `new RegExp(p)` repeated, one pattern | 2,186 | 1,919 |
| repeated, and used | 4,739 | 4,732 |
| unique patterns with a Hebrew/Arabic range, never used | 81,704 | 13,188 |
| unique patterns, used once | 83,451 | 85,257 |
| literal | 258 | 257 |

The warm page (`run --tiered`) went from 241.5M to 223.5M instructions
(-7.4%). The regex engine fell from 9.4% to 2.9% of the page's samples, of
which the validating parse is 2.5%. octane-regexp and app-text changed by
+0.03% and +0.04%.
