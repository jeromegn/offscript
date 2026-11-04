# Recompiling an updated script

Lane: compile-reuse. Goal: when a site ships a new version of a big bundle, the
browser's background compile should cost only what changed. Bowser compiles
page units with Ferroscript and their native code with Wasmtime's quick tier
(`units::quick_module`, `OptLevel::None`); Wasmtime can reuse each function's
native code from an incremental compilation cache keyed by the function's
Cranelift IR (`Config::enable_incremental_compilation`, Bowser's
`settings.wasm_incremental`). This lane measured how much of that reuse real
updates allow, why almost none happened, and makes a unit's numbering stable
across versions so that it does.

Measurements: Ryzen 9 7950X, shared with other agents; release builds
(`scripts/cargo.sh build --release`) of base `07f64d67` and of this branch
before its merge of trunk `be4c284f`;
Wasmtime's cache kept in memory by `examples/unit_reuse_probe.rs` (`cache`),
8 Rayon threads unless noted. CPU times are process CPU of one `Module::new`
on a loaded host (±20% between series); hit rates are exact.

## The versions

YouTube's player `base.js` (`player_es6.vflset/en_US`), fetched 2026-11-03
from `https://www.youtube.com/s/player/<id>/player_es6.vflset/en_US/base.js`
and kept in `/data/ferro-agents/bench/youtube-versions/` (`<id>-es6.js`). The
ids came from Wayback snapshots of `https://www.youtube.com/iframe_api`
(earlier ones), the watch page's `jsUrl` and the current `iframe_api`.

| Id | In use | Bytes | SHA-256 |
| --- | --- | ---: | --- |
| `57bae81f` | by 2026-10-01 | 2,609,173 | `0e16311ef5b046d3393a2cde857c4f41212d1d739a6385e410d7aa55ca3eb8da` |
| `0229cd64` | 2026-10-18 | 2,614,831 | `b73b6144569810b8a0a07028ee090194cd1c6aa36f45c22f2aa7ec8310ff40a7` |
| `cbcfbf2f` | 2026-10-24 | 2,621,395 | `7c0e081a9ff0c4139a7dc61cd7e7281237446febfbb342e5d3f0852f370d982f` |
| `11a45ffb` | 2026-10-30 (the bench's `base.js`, byte-identical) | 2,658,706 | `f3107859577bc3227f8127ebce7e2baeae3e506a555ef28835f6f4be892784c3` |
| `ef321720` | 2026-11-03 (`iframe_api`) | 2,659,553 | `5ddbb555f23ec9e004f65792439c04705b056f5128eed7d1799099e58f8f9f4a` |
| `4a1e575f` | 2026-11-03 (watch page) | 2,661,763 | `b6cb7a9881b35913c87917497f211d499f23000c090b845beeadef0e334c53cb` |

Synthetic updates of `11a45ffb` (`synthetic/` beside them) separate the
effects: `edit5` adds `void 0;` to five function bodies spread through the
file, `edit5-strings` adds a new string literal to each instead, `insert-top`
adds `var fsInserted=function(a,b){return{fsInsertedKey:a,fsOther:b,label:"fs
inserted string"}};` at the top of the bundle's closure and `append-end` the
same at its end (SHA-256 `6e2fa883...`, `14881783...`, `8a7e8b63...`,
`b561980c...`).

For comparison, two releases of bundles minified with other tools, in
`/data/ferro-agents/bench/other-versions/` (jsDelivr): Vue
`3.4.37`/`3.4.38` `dist/vue.global.prod.js` (`9bbc71e9...`, `b50eeefe...`) and
React DOM `18.2.0`/`18.3.1` `umd/react-dom.production.min.js` (`21758ed0...`,
`35f4f974...`).

## How much changes

`scripts/js-function-diff.py OLD NEW` splits both versions into functions
(declarations, expressions, methods and arrows), each reduced to its own
tokens with nested functions as placeholders, as the compiler emits each as
its own Wasm function, and matches the new version's functions with the
old's: byte-identical, identical after renaming the function's own locals,
also its free variables (captured or global names), and also property
names; each function counted once, at its first level.

| Pair | Functions | Identical | + locals renamed | + free variables | + properties | New or edited |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `ef321720` → `4a1e575f` | 15,475 | 17.1% | 0.9% | 10.2% | 58.2% | 13.6% |
| `11a45ffb` → `ef321720` | 15,469 | 12.9% | 0.8% | 8.7% | 56.3% | 21.3% |
| `cbcfbf2f` → `11a45ffb` | 15,450 | 8.6% | 1.1% | 5.8% | 54.6% | 29.8% |
| `0229cd64` → `cbcfbf2f` | 15,158 | 0.8% | 4.5% | 4.0% | 65.6% | 25.2% |
| `57bae81f` → `0229cd64` | 15,123 | 0.8% | 4.5% | 3.8% | 62.5% | 28.4% |
| Vue 3.4.37 → 3.4.38 | 1,090 | 68.9% | 1.3% | 12.2% | 5.3% | 12.3% |
| React DOM 18.2.0 → 18.3.1 | 493 | 17.9% | 12.2% | 20.9% | 33.0% | 16.0% |

Shares are of the new version's own bytes (by function count, the identical
share of the YouTube pairs is 4-45%). The YouTube player is built by Closure
Compiler with property renaming: a release that adds a property or a
function renames most others (`g.jc(...)` becomes `g.ic(...)`, `b.j` stays,
`{JR:d,faa:e}` becomes `{IR:d,faa:e}`), so 54-66% of the code differs only
in names that compile to data addresses. Releases a few days apart keep
13-17% of the code byte-identical, and 22-28% up to renamed locals and free
variables; those two weeks apart, under 10%. Over 96% of identical functions
keep their relative order. Bundles minified without property renaming (Vue,
terser) keep about 70% byte-identical and over 80% up to renamed variables.

## Why nothing was reused

Wasmtime's incremental cache keys each function by its Cranelift IR: the
instructions, constants and vmctx offsets, but not the indices of the
functions it calls (relocations) nor its position in the module. As
Ferroscript emitted units, an unchanged JavaScript function's IR still
changed with:

- **Cranelift's context reuse (the quick tier).** Cranelift 0.137's
  `DataFlowGraph::clear` keeps the exception tables of the functions a pooled
  context compiled before, and the cache key hashes them. Wasmtime's quick
  tier reuses contexts, so even an identical module hit 3.8% of its
  functions. Fixed in the vendored Wasmtime glue (below).
- **Data addresses.** Strings, names and encoded literals are placed in
  first-use order, so a new string moves every later one; property sites'
  cells follow the data, and closures' source descriptors follow both
  (`Function.prototype.toString`).
- **Code-table indices**, ranked by Wasm function name, which counts
  anonymous functions in order (`function-N`).
- **Environment slots**: hoisting puts every `var` before every function
  declaration, so one more `var` in a bundle's top-level closure renumbers
  the slots of all its functions, which thousands of functions read.
- **The instance's layout.** Wasmtime addresses imported tables, globals and
  tags after all imported functions, defined globals after all imports, and
  functions referenced as values (`ref.func`) by their order; type indices
  follow which runtime types a unit uses, and each tag's exception type is
  defined after all of the module's types and trampoline types, so any
  change in the number of types moves every `throw` and `catch`.

`unit_reuse_probe diff OLD NEW` compares two units' functions with more and
more immediates abstracted. For units compiled by base:

| Pair | Identical bodies | + calls (Cranelift's view) | + every `i32.const` | + every immediate |
| --- | ---: | ---: | ---: | ---: |
| `edit5` | 100.0% | 100.0% | 100.0% | 100.0% |
| `edit5-strings` | 13.8% | 13.8% | 100.0% | 100.0% |
| `insert-top` | 2.4% | 8.6% | 93.4% | 95.7% |
| `append-end` | 3.7% | 14.4% | 98.6% | 98.7% |
| real, `ef321720` → `4a1e575f` | 2.4% | 8.0% | 86.8% | 90.3% |
| real, `11a45ffb` → `ef321720` | 1.0% | 3.3% | 73.4% | 82.2% |
| real, `cbcfbf2f` → `11a45ffb` | 0.8% | 2.4% | 61.0% | 71.4% |

(Shares of the new unit's function body bytes.) Compiling is deterministic:
edits that add no name leave every other function byte-identical. Nearly all
of the rest is numbering; for the real pairs it includes the renamed
properties' addresses, so only the share the JavaScript comparison found
unchanged up to renamed variables (22-28%) is reusable without following
renames.

## Changes

1. **Cranelift contexts** (`vendor/wasmtime-internal-cranelift`, recorded in
   its `ferroscript.patch` and provenance): a pooled context's exception
   tables are cleared when it is reused. Generated code is unchanged (the
   stale tables were never referenced); an identical recompile now hits 100%
   on both tiers.
2. **Padded imports** (`units::pad_imports`, every large unit): a unit with
   at least 128 imported functions imports its first function again until
   their number is a multiple of 64, and its globals to a multiple of 32
   (from 64), after the real imports. A version that imports a few more or
   fewer runtime functions keeps every table, global and tag offset. Cost:
   at most 63 + 31 duplicate imports (about 1.5 KB of Wasm and 2 KB of
   instance context for `base.js`).
3. **Layout records** (`src/layout.rs`). A compile can follow the numbering
   of the previous version of its script and record its own:
   `units::compile_script_layout(source, options, previous)`,
   `browser::page::compile_eager_layout(scripts, previous)` and, in the CLI,
   `FERROSCRIPT_LAYOUT_FROM=FILE FERROSCRIPT_LAYOUT_OUT=FILE ferroscript
   compile --link runtime`. With a record:
   - strings and encoded literals go where the previous version placed the
     same bytes; new data, the name tables and the property sites of new
     functions go after everything the previous version used (data in as
     many passive segments as it has runs, split at gaps of 4 KiB);
   - each function is recognized by its code with names normalized (its
     own, its locals', labels, other unit functions' and unit types', and
     closures' descriptor placeholders), hashed after the unit's passes;
     equal codes are told apart by their order. A function the previous
     version had keeps its code-table index, its property sites' block
     (when it has as many sites) and its closures' source descriptors;
   - large environments (32 or more bindings, a bundle's top-level closure)
     keep the previous order of their bindings, new ones last (only when the
     previous order covers 90% of them, so another function's never
     applies);
   - imports, defined globals, code-table indices and functions referenced
     as values keep their order; a removed one's place goes to a new one
     first, and otherwise stays a hole (a duplicate import, an unused
     global, a null table entry, an empty placeholder function), so later
     indices stay;
   - the unit defines every runtime type, and its type section is padded
     (distinct `i8` structs at its end) until Wasmtime's count of interned
     types, which `units::pad_type_section` reproduces including trampoline
     types, is a multiple of 64, which fixes the exception types' indices.

   Every choice is one valid layout among others, so a record of another
   script, version or compiler build costs reuse, never correctness: hints
   are only followed for the same runtime, options and code-table base, a
   hinted address is used once, and data is placed at an old address only
   for bytes of the length recorded there. A record is not followed once
   half of the memory it describes is holes (`MAX_WASTE`), so the layout
   starts afresh every few versions; numbering spaces with holes fall back
   the same way. Compiles without a record open no session and are
   byte-identical to before (apart from 2).

## Results

Wasmtime's incremental cache, kept in memory (`unit_reuse_probe cache`): the
second version's hits, and its CPU time as a share of the first version's
in the same run (each pair in its own process, 8 threads; the first
version's cold compile took 11-18 CPU-seconds on the quick tier and 17-22 on
the full one, depending on load).

Quick tier (`OptLevel::None`, what Bowser uses for page units):

| Second version | Base | + Cranelift fix | + padding | Layout records |
| --- | ---: | ---: | ---: | ---: |
| identical | 3.8% | 100%, 0.34 | | 100% (same) |
| `edit5` | 3.9% | 100%, 0.34 | | 100%, 0.29 |
| `edit5-strings` | 3.6% | 61.0%, 0.89 | | 100%, 0.34 |
| `insert-top` | 3.6% | 35.2%, 0.98 | | 99.7%, 0.40 |
| `append-end` | 3.5% | 38.1%, 0.94 | | 99.7%, 0.39 |
| `11a45ffb` → `ef321720` | 3.5% | 8.9%, 1.06 | 16.4% | 50.3%, 0.87 |
| `ef321720` → `4a1e575f` | 3.9% | 34.4%, 0.96 | 34.4% | 57.1%, 0.85 |
| `cbcfbf2f` → `11a45ffb` | not measured | 8.6%, 1.05 | 15.1% | 40.8%, 0.93 |

Full tier (the engine's own optimization, which the CLI caches and the
runtime uses; the context bug did not affect it):

| Second version | Base | Layout records |
| --- | ---: | ---: |
| identical | 100%, 0.38 | |
| `edit5` | 100%, 0.33 | 100%, 0.33 |
| `edit5-strings` | 59.9%, 0.81 | 100%, 0.33 |
| `insert-top` | 33.6%, 0.90 | 99.7%, 0.39 |
| `append-end` | 36.0%, 0.92 | 99.7%, 0.39 |
| `11a45ffb` → `ef321720` | 6.5%, 0.98 | 48.5%, 0.86 |
| `ef321720` → `4a1e575f` | 32.8%, 0.95 | 56.2%, 0.95 |
| `cbcfbf2f` → `11a45ffb` | 6.4%, 1.06 | 38.3%, 0.92 |

Hit rates count functions and trampolines (about 36,000); CPU shares are
noisy to about ±0.05. When nearly every function hits, Wasmtime still spends
about a third of a cold compile translating each function to CLIF to compute
its key, deserializing and linking. Between real YouTube releases the
functions that hit are mostly small ones (the large ones are the renamed
ones), so 40-57% of the functions save 5-15% of the time.

Sizes, for `base.js`: the incremental cache holds 86 MB after the first
version on the quick tier (81 MB on the full one); a second version adds
0-12 MB after edits or insertions and 65-77 MB between real releases. A
layout record is 1.9-2.0 MB (postcard; strings and literals by a 64-bit hash
and length, functions by identity). A recorded unit is 0.27% larger than
before (12,557,453 bytes for `11a45ffb`: every runtime type and the type
padding); a unit following a record 0.3-1.9% (placeholders, kept holes,
several data segments). Compiled without a record, a unit grows only by
the import padding (7.2 KB, 0.06%, for `4a1e575f`).

## Our own compile

Of the 12.0 s that compiling `base.js` as a unit took (cold eager compile,
`857e7824`), the phases are: parse 0.83 s and lower 0.65 s (whole script),
binding analysis 1.39 s, numeric locals 2.75 s, the other passes 1.2 s,
names, sources and tables 2.24 s (function tables, scalar arguments and the
call protocol 1.3 s, over the whole call graph), late per-function passes
0.6 s, printing and encoding 2.06 s. About 60% is per function, but every
function's lowering depends on the scope analysis of the whole script, its
numeric and call-protocol facts on its callers and callees, and its code on
the numbering above. A per-function cache of our phase would have to key
each function by its source and every fact it used, and for YouTube's real
updates only 13-17% of the code is byte-identical (22-28% up to renamed
variables): even skipping all per-function work for those functions would
save about 1-2 s of 12 s. That does not justify a cache now. For bundles
like Vue's (70-80% unchanged) it would, and the identities and stable
numbering here are what such a cache would key on.

The layout session itself costs 5% of our compile: compiling `4a1e575f`
took 66.9 G instructions on base, 66.7 G on this branch without a record,
70.3 G recording one and 70.5 G following `ef321720`'s (`perf stat -e
instructions:u`, release builds). Most of it is hashing every function's
code (0.26-0.39 s); peak memory moved from 834 to 850 MiB.

## What Bowser needs

- **Enable the incremental cache** for page units: `settings.wasm_incremental`
  is off by default, and the compile worker disables it with the other
  caches only under `no-cache`. With the context fix, the quick tier (which
  Bowser uses for page units) hits.
- **Make the function store fit a bundle.** `wasm_function_cache.rs` keeps
  8,192 direct-mapped 32 KiB slots (256 MiB). `base.js` alone stores about
  36,000 entries, 86 MB on the quick tier (81 MB on the full one), so an
  identical recompile could hit at most a fifth of its functions there, and
  every big unit evicts the previous one. A store sized by bytes (128-256 MiB
  for two versions of a bundle like this), with keys hashed into many more
  slots or a content-addressed directory, and least-recently-used eviction,
  would hold them.
- **Keep layout records.** Call `browser::page::compile_eager_layout`
  (or `units::compile_script_layout`) with the record of the previous
  version of the page's scripts, and store the new record (version 2 was
  about 2 MB for `base.js`, postcard; version 3 sizes are below) next to the
  cached unit. A record only helps the
  next version of the same scripts; YouTube's player URL contains its
  version (`/s/player/<id>/...`), so the key should be the page or the
  script URL without such a segment (or the record of the most similar
  cached script). Records are trusted like the unit cache: they only steer
  numbering, never what code does, so a wrong one costs reuse only.
- Nothing changes in how units are linked or run.

## What is left

- **Following renames.** Implemented by the next lane below. The estimate
  of about 85% reuse from abstracting every integer was an upper bound;
  real naming-domain conflicts and numbering differences leave a gap. See
  [Following renames](#following-renames-lane-rename-reuse) for the measured
  results and remaining costs.
- **Floors.** Even with every function hit, Wasmtime still translates each
  function to CLIF to compute its key: the quick tier's 11-12 CPU-seconds for
  `base.js` go down to 3.5-4.6, not to zero. Skipping translation would need a
  key of the function's Wasm bytes and the module context it depends on.

## Tools

- `scripts/js-function-diff.py OLD.js NEW.js [--json]`: the JavaScript
  comparison above.
- `examples/unit_reuse_probe.rs`: `cache [--quick] [--serial] A.wasm B.wasm
  ...` (needs `--features test262-cache`) compiles modules in order with one
  in-memory incremental cache and prints lookups, hits, stored bytes and
  times; `diff A B` the abstraction levels; `explain A B LEVEL N` the
  immediates that differ; `sections` and `types` the index spaces.
- `FERROSCRIPT_LAYOUT_DEBUG=1` prints what a layout session kept;
  `FERROSCRIPT_LAYOUT_DUMP=FILE` lists every function's identity.

## Gates

At the merge of trunk `be4c284f` (`d8ce620b`): `scripts/agent-cargo.sh test
--lib --test js_regressions --test pipeline --test retained --test buffers
--test modules --test cli --test benchmark` with both JavaScript
configurations passes (262 library tests, 570 regressions); the stratified
Test262 sample passes 559 of 559 variants in the shipping configuration and
without the optional passes, as recorded for trunk; `scripts/agents.py
check` passes. The performance gate against a release build of `be4c284f`:
every workload's instructions, compile instructions and output bytes are
unchanged (whole modules are byte-identical; only units change). The first
run failed only `navier-stokes.score` (-36%, with deltablue +36% and richards
+27% in the same run: the host's noise); the rerun passed every metric
(scores -5.5% to +0.6%).

## Following renames (lane: rename-reuse)

Based on `bf13b73b` (including compile-reuse's layout records). All changes are
behind the existing layout-record APIs; ordinary compilation does not collect
fingerprints or consult rename maps. The runtime and compiler IR name
representations are unchanged.

### Inference and placement

Version 3 records add a dictionary of source name spellings and per-function
own-body fingerprints. The real parser supplies function-body spans; immediate
nested bodies become placeholders. A small heuristic tokenizer keeps literals
exact and numbers identifier occurrences in first-use order, separating
properties from variables. It is deliberately not another JavaScript parser:
unusual syntax can lose matches or suggest an unhelpful permutation, while
code generation still uses the fully parsed new source. Only structural hashes
unique in both versions vote. Each distinct referenced name gets one vote per
matched function. Property and variable votes compete in the single runtime
name-address namespace; descending vote count and dictionary order choose a
deterministic injective assignment. If fewer than 5% of the property votes
change spelling, the compiler keeps exact-name hints: scope-local variable
renames are insufficient evidence for a bundle-wide permutation. This avoids
moving the stable names of bundles such as Vue and React DOM. Inputs with no
property votes can still infer identifier-only permutations. No hash-table
iteration order affects the result.

A renamed name can occupy its predecessor's allocation when its UTF-16 bytes
fit there. All claimed addresses are removed from exact-byte hints before the
new hints are installed, so cycles work independently of first-use order.
Non-fitting names, unknown names and names whose old allocation was runtime
rather than unit data keep the general placement path. Every allocated address
is still used once. The new bytes, their actual lengths, literal values,
reflection metadata and function source descriptors always come from the new
script. A wrong inference only chooses a different valid layout.

Function layout matching now reserves exact post-pass code matches first, then
pairs remaining functions by their Wasm instruction shape with `i32.const`
values abstracted, in order. This preserves code-table entries, declared-function positions,
property-site blocks and source descriptors when a remaining name or numbering
difference would otherwise move all of those too. Exact and shape hashes share
one instruction traversal, local/label maps and formatting buffer. The record
keeps exact identities separately from persistent layout identities, so a
shape match cannot masquerade as unchanged code on the next compile. Changed
constants and ambiguous shape groups can share layout choices; no body or
optimization result is taken from the predecessor.

### Work and retention

Fingerprint collection visits the already parsed AST once, sorts body spans,
then scans each body's own bytes once. Immediate-child lists avoid quadratic
rescanning of deeply nested functions. Sparse UTF-8 corrections translate
parser positions without an eight-byte entry for every ASCII character in a
minified Unicode-containing bundle. The name dictionary borrows source slices
during collection and copies each retained spelling once. Span collection
stops at its function limit; UTF-16 hint hashing shares one scratch buffer
rather than allocating two byte vectors per accepted name pair. The inference uses
bounded maps over fingerprints and references, sorts the candidate edges once,
and releases the previous evidence after placement. No process-global cache,
previous source buffer, parsed AST or guest root is retained.

Limits per record: 65,536 names, 2 MiB of spelling bytes, 65,536 fingerprints,
1,048,576 references, 4,096 distinct references per fingerprint, and 16 MiB of
source scanned across the page. Limits only reduce evidence; compilation and
the old exact-hint fallback continue. The other record fields scale with the
compiled unit, as before. Hosts still bound serialized-record size and age.
Version 2 records are ignored on decode rather than failing a compile.

### Reproducing the measurements

`scripts/rename-reuse-probe.py --base BASE --candidate CANDIDATE --probe PROBE
--out DIRECTORY` uses the sources listed above. It warms each CLI's runtime
cache, records fresh predecessor layouts, and independently follows them for
all five consecutive YouTube pairs, `0229cd64` → `4a1e575f` (16 days), Vue and
React DOM. It retains every unit, record, compile log, `perf stat` instruction
count, CPU/peak-memory measurement and a `compiles.json` in the output directory.
It does not build or fetch anything. `--kinds candidate` reruns just the
candidate while preserving base measurements and units in an existing output
directory.

`unit_reuse_probe reuse OLD NEW` is a streaming comparison of exact Wasm bodies
and bodies with direct calls to defined functions abstracted (their targets are
relocations in Wasmtime's key). Other immediates and function signatures remain
exact. This is conservative about module type indices and is separate from
actual native-cache hits. `cache --quick --bowser` uses the quick tier, fuel,
epoch interruption, no inlining and Bowser's heap/stack settings. The same probe
and a fresh in-memory cache per pair measure base and candidate units. Cold
compiles can hit duplicate bodies within the first unit too; cache percentages
below count all functions/trampolines, as in the earlier lane's tables.

### Release-pair results

Measured 2026-11-03/04, release builds of base `bf13b73b` and candidate `8b11259b`,
Ryzen 9 7950X, shared host. Base was archived inside this worktree and built
with `scripts/cargo.sh build --release`, with separate `target/release-base`
and `target/release-candidate` directories; no other checkout was modified.
The matrix ran on CPUs 14,15, with 8 Rayon threads, warmed runtime caches and
independent fresh predecessor layouts. All ten fresh recorded units are
byte-identical between base and candidate; only following a record changes
the emitted unit.

All entries below are percentages, base → candidate. Exact and call-normalized
columns count defined Wasm functions (including compiler helpers); the byte
column weights the call-normalized matches by body size. Actual cache hits
include Wasmtime trampolines too.

| Pair | Exact Wasm functions | + defined-call relocations | Body bytes at that level | Native cache hits |
| --- | ---: | ---: | ---: | ---: |
| `57bae81f` → `0229cd64` | 17.6 → 27.1 | 30.3 → 41.9 | 6.3 → 8.4 | 31.2 → 42.6 |
| `0229cd64` → `cbcfbf2f` | 17.8 → 30.8 | 37.5 → 53.3 | 9.5 → 12.4 | 38.2 → 53.8 |
| `cbcfbf2f` → `11a45ffb` | 20.9 → 35.0 | 38.6 → 56.8 | 10.9 → 15.7 | 40.8 → 58.9 |
| `11a45ffb` → `ef321720` | 24.6 → 37.8 | 48.8 → 64.2 | 15.3 → 19.0 | 50.8 → 66.1 |
| `ef321720` → `4a1e575f` | 27.5 → 39.0 | 59.0 → 72.8 | 21.2 → 25.4 | 59.5 → 73.3 |
| `0229cd64` → `4a1e575f` | 16.8 → 28.9 | 29.0 → 43.9 | 6.7 → 9.4 | 31.5 → 46.5 |
| `vue-old` → `vue-new` | 48.4 → 51.2 | 88.9 → 92.0 | 70.2 → 71.0 | 25.0 → 25.1 |
| `react-old` → `react-new` | 40.1 → 55.7 | 40.9 → 56.1 | 14.0 → 15.8 | 55.4 → 69.7 |

The four updates separated by at most six days hit **53.8–73.3%**, versus
38.2–59.5% before. The 17-day first pair and 16-day direct pair remain below
half. The earlier 85% estimate is not achieved: it abstracted *all* integer
immediates, whereas some name permutations conflict, some names belong to the
fixed runtime, changed name lengths do not always fit, and post-pass numbering
can still differ. Most reused functions are small; even the closest pair
reuses only 25.4% of body bytes at the call-normalized level.

Vue's 92% body-function match does not mean 92% native hits: its padded
function imports grow from 256 to 384 between these releases, moving
Wasmtime's context offsets. This predates rename inference. Keeping exact
name hints in bundles with mostly stable properties avoids the initial Vue
regression; final Vue and React DOM cache rates both improve.

### Compiler and storage costs

Compile instruction counts are primary; CPU and wall times varied sharply with
host load. Instructions below are billions, record sizes decimal MB, and
compiler peaks MiB (`wait4` maximum RSS, including temporary copies and retained
allocator capacity). Unit growth compares with the base's following unit /
with a fresh candidate unit of the same new source.

| Pair | Compile instructions, base → candidate | New record MB | Unit growth: base-follow / fresh | Compiler peak MiB |
| --- | ---: | ---: | ---: | ---: |
| `57bae81f` → `0229cd64` | 66.27 → 66.92 (+0.98%) | 3.084 | +1.75% / +2.64% | 931 → 928 |
| `0229cd64` → `cbcfbf2f` | 66.69 → 67.09 (+0.60%) | 3.089 | +1.43% / +2.19% | 909 → 945 |
| `cbcfbf2f` → `11a45ffb` | 67.34 → 67.98 (+0.94%) | 3.119 | +0.79% / +1.87% | 961 → 941 |
| `11a45ffb` → `ef321720` | 67.59 → 68.05 (+0.68%) | 3.124 | +0.54% / +1.88% | 916 → 906 |
| `ef321720` → `4a1e575f` | 67.40 → 68.15 (+1.11%) | 3.126 | +0.29% / +1.87% | 937 → 877 |
| `0229cd64` → `4a1e575f` | 67.40 → 68.16 (+1.13%) | 3.130 | +1.54% / +2.23% | 939 → 912 |
| `vue-old` → `vue-new` | 3.87 → 3.92 (+1.42%) | 0.227 | -0.10% / +1.43% | 137 → 138 |
| `react-old` → `react-new` | 2.34 → 2.36 (+1.21%) | 0.142 | -0.10% / +2.14% | 101 → 98 |

Recording a fresh layout costs 0.5–0.8% more compile instructions for
YouTube and 1.2–1.9% for the smaller bundles in this series; following adds 0.6–1.1% for YouTube (about 0.4–0.8 G instructions),
1.2–1.4% for the smaller bundles. Fingerprint collection took 44–242 ms wall
and inference 7–34 ms in the sampled YouTube logs; timings include host
contention. Whole compile CPU was roughly 12–15 s for YouTube in the final
matrix. Per-function normalization maps, anchor/identity maps and serialization
still allocate; all are compilation-scoped, and the extra shape hash shares
existing traversal work. No front-end results or semantic analyses are cached.

YouTube records grow from about 2.0 MB encoded to 3.05–3.13 MB. These are
serialized sizes, not decoded resident sizes; vectors, strings, maps and
serialization buffers coexist during a compile. The measured compiler peaks
above count that work. Their run-to-run spread exceeds most differences, so
this is not evidence of a resident-memory reduction. The runtime/code carried
by ordinary whole modules is unchanged: the minimal Zoo output remains
965,300 bytes, and all seven gate outputs have identical byte sizes.

Address-space retention is distinct from serialized size: fresh YouTube
layouts occupy 4.20–4.27 MiB of unit data arena; following these predecessors
occupies 6.10–7.05 MiB, with 29.9–40.4% holes. The base's following layouts span
7.32–7.64 MiB, so the new placement reduces that retained span by
0.5–1.3 MiB. These are linear-memory address spans, not a measurement of every
hole page's physical residency. Existing 50% waste limits restart the next
layout when necessary; this matrix uses independent predecessor records and
does not measure a long cumulative record chain. Following Vue spans 0.24 MiB
versus 0.18 MiB fresh; React DOM 0.21 versus 0.15 MiB.

### Quick-tier native CPU

To reduce the matrix's timing noise, base and candidate were remeasured
alternately on CPUs 12–15,28–31 (four physical cores with SMT), with eight
Rayon threads and a new in-memory incremental store per pair. The table uses
medians of three repetitions; the uncertain October-30, 16-day and Vue pairs
were repeated nine times. Every repeated hit count is identical. CPU is process
CPU summed across workers; wall time is reported only. The ratio divides the
new unit's native CPU by the same run's cold predecessor CPU; those cold units
are byte-identical for base and candidate.

| Pair | Repetitions | Native CPU seconds, base → candidate | CPU / cold CPU | Wall seconds, base → candidate |
| --- | ---: | ---: | ---: | ---: |
| `57bae81f` → `0229cd64` | 3 | 21.263 → 20.613 | 0.978 → 0.947 | 4.723 → 3.964 |
| `0229cd64` → `cbcfbf2f` | 3 | 20.420 → 20.108 | 0.924 → 0.872 | 4.073 → 4.824 |
| `cbcfbf2f` → `11a45ffb` | 3 | 20.611 → 19.729 | 0.926 → 0.865 | 4.737 → 4.454 |
| `11a45ffb` → `ef321720` | 9 | 18.435 → 17.789 | 0.879 → 0.833 | 3.391 → 3.608 |
| `ef321720` → `4a1e575f` | 3 | 18.692 → 17.517 | 0.838 → 0.800 | 4.828 → 4.362 |
| `0229cd64` → `4a1e575f` | 9 | 19.967 → 19.818 | 0.950 → 0.938 | 4.008 → 4.097 |
| `vue-old` → `vue-new` | 9 | 1.561 → 1.548 | 0.887 → 0.870 | 0.327 → 0.285 |
| `react-old` → `react-new` | 3 | 0.872 → 0.864 | 0.839 → 0.802 | 0.313 → 0.269 |

The five consecutive YouTube pairs save 0.3–1.2 native CPU-seconds by these
medians (about 1.5–6.3%), while our own compile adds roughly 1% of its
12–15 CPU-seconds. The 16-day pair saves only 0.15 native CPU-seconds, close
to the estimated extra compiler work; a net CPU saving there is not established.
Vue and React DOM changes are small enough to be within timing noise. This is
not an 85%-hit or multi-fold speedup: translation to CLIF still runs on hits,
and the newly reused functions are mostly small. The three-run CPU ranges for
`cbcfbf2f` → `11a45ffb`, for example, overlap: base 19.1–20.7 s and candidate
17.7–21.1 s. Raw measurements, including every cold compile and range, are in
`target/rename-measure/releases/repeat-*.log` and `native-summary.json`; the
matrix's compilation CPU, wall, instructions and peaks are in `compiles.json`.

### Validation and remaining work

At `8b11259b`, after merging `test262/trunk` (already at `bf13b73b`): the full
requested `FERROSCRIPT_JS_VARIANTS=default,unoptimized` command passes, including
267 library tests (14 ignored), 570 JavaScript cases, 20 module tests, 5 buffer
checks, 12 CLI tests, 4 benchmark tests, 6 retained checks and 9 pipeline tests.
Both stratified Test262 samples pass 559/559 variants. The shipping sample is
recorded with `scripts/test262-progress.py record`; no shared ledgers or gates
were edited. `scripts/agents.py check --path .` passes.

The requested release Zoo gate on CPUs 16,17 with one repetition passes. Earlier
runs failed only noisy wall metrics (`crypto.score`, then
`minimal.compile_seconds`); final runtime instruction changes are below 0.02%,
compile instructions decrease about 0.1–0.2%, and output sizes are unchanged.
The final test jobs were kept off CPUs 0,1,16,17 (including SMT siblings).

The 85% estimate and majority reuse on the two longer gaps remain unfinished.
A shared name-address namespace cannot represent every independently renamed
minifier domain: on the closest pair, unique matching source bodies voted
`O` → `O` 387 times and `Q` → `O` 151 times. Both new spellings need one
canonical key, so both predecessor addresses cannot be preserved by an
injective placement. Runtime-owned names cannot be permuted at all. Some
remaining numbering changes and ambiguous body groups also lose matches.

A broader solution would give name references relocations or an indirection
whose slots can survive such aliases, and address import/type bucket cliffs
such as Vue's. That crosses the IR/runtime representation boundary and needs
runtime instruction and memory measurements; this lane leaves it to work
coordinated with interned-names. It does not add a per-function front-end cache,
change Bowser, increase its cache capacity, or claim 85% reuse. A host still
needs the record contract in `docs/host-contract.md` and a byte-bounded native
cache with enough entries; the measured two-version stores hold roughly
180–200 MB of keys and serialized values for YouTube with fuel and epoch
interruption enabled. That payload count excludes the probe's hash-map and
allocator overhead and Wasmtime's live compilation/module state.
