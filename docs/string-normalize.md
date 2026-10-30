# String.prototype.normalize and canonical equivalence

`String.prototype.normalize` implements NFC, NFD, NFKC and NFKD for Unicode 17,
the version the pinned Test262 expects (its RegExp property escapes are
generated from Unicode 17.0.0). `String.prototype.localeCompare` treats
canonically equivalent strings as equal, as the specification requires. Both
are runtime builtins (`String_normalize` and `String_localeCompare` in
`vendor/jawsm/src/wasm.rs`); the Unicode data and algorithm live in a separate
Wasm module that is linked only into programs that can reach them.

Before this change `normalize` returned ASCII text and threw a TypeError for
anything else, and `localeCompare` compared UTF-16 code units, so `"ö"`
and `"ö"` differed.

## The normalizer

`crates/normalizer` is a `no_std` crate over
[ICU4X](https://github.com/unicode-org/icu4x) `icu_normalizer` 2.3.0 with its
compiled data (ICU 78, Unicode 17; 2.4 moved to Unicode 18). `scripts/build-normalizer.sh`
builds it for `wasm32-unknown-unknown` into `src/normalizer.wasm` (122,829
bytes, checked in). It is linked like the RegExp engine
(`src/regex_engine.rs`, docs/regexp-engine.md): the generated runtime declares
an empty placeholder memory exported as `fs-norm:memory` and four stubs exported
as `fs-norm:NAME`; `regex_engine::link` appends the module's code and data,
gives it the placeholder memory and replaces each stub body with a direct call.
`link` now takes a list of engines, each independent: a runtime that declares
only one placeholder gets only that engine. The REPL shares both engines
between cells.

The exports work on buffers in the normalizer's own linear memory:

| Export | Meaning |
| --- | --- |
| `fs_norm_input(units)` | reserve `units` input code units, return their address |
| `fs_norm_normalize(units, form)` | normalize the input to form 0..3 (NFC, NFD, NFKC, NFKD); -1 when it already is, else the output length; -2 when too long |
| `fs_norm_output()` | address of the normalized text |
| `fs_norm_compare(first, total)` | compare the NFD of the two strings that make up the input |

The ICU4X data is borrowed in place from the module's data segment: nothing is
decoded at start-up and no table is built, so the first call costs no more than
later ones. The wrapper (`lib.rs`) feeds `normalize_iter` from UTF-16, so no
UTF-8 copy exists. An unpaired surrogate is a starter that composes with
nothing, so the text is normalized in runs between such code units and each
lone surrogate is copied through (`'\ud800'.normalize()` is `'\ud800'`).

Output is compared with the source as it is produced. While the two agree no
output is stored, so a string that is already normalized allocates nothing in
either module and the runtime returns the receiver itself; the first
difference copies the agreeing prefix and continues into the output buffer.
The buffers are `Vec<u16>`s that keep their capacity between calls and shrink
again when a call needs less than a quarter of a buffer larger than 64 Ki
units, as the RegExp engine's do. Wasm linear memory cannot shrink, so a very
large string leaves the module's memory at its high-water mark (about four
bytes per unit of the largest string normalized, for input and output).

The crate's `tests.rs` runs the whole Unicode 17.0.0 `NormalizationTest.txt`
(all of Part 0 to 3, and every scalar value not listed in Part 1 must be
unchanged) when `FERROSCRIPT_NORMALIZATION_TEST` names the file:

```sh
curl -O https://www.unicode.org/Public/17.0.0/ucd/NormalizationTest.txt
FERROSCRIPT_NORMALIZATION_TEST=$PWD/NormalizationTest.txt \
  scripts/cargo.sh test --offline --release --manifest-path crates/normalizer/Cargo.toml
```

It also checks the bounds below against all of Unicode and has an ignored
`exhaustive_checksum` test: an FNV-1a hash of the four forms of every code
point (unpaired surrogates included), alone and in three contexts. The same
loop written in JavaScript produces the
same hash, `bf2655fa`, when run by the compiled program (`checksum.js`), which covers the
runtime's copying and offsets for every code point.

## The runtime builtins

`normalize` follows the specification's order: receiver (`RequireObjectCoercible`
then `ToString`), then the form (`undefined` is `"NFC"`, anything else is
converted and must be one of the four names, else a RangeError, even for text
that needs no work). Then:

1. It scans the receiver for the first code unit at or above a bound below which
   text is in the form already and cannot combine with its neighbours: U+0300
   for NFC, U+00C0 for NFD, U+00A0 for NFKC and NFKD (tight; the crate's tests
   check each against the whole of Unicode). ASCII and Latin-1 text, the usual
   case, never reaches the normalizer and is returned unchanged without copying.
2. Otherwise it copies only the text from the starter before that unit into the
   normalizer, so a long ASCII prefix is neither copied nor normalized.
3. If the normalizer reports the text unchanged it returns the receiver. If not
   it builds the result from the receiver's unchanged prefix and the
   normalizer's output in one allocation.

`localeCompare` converts the receiver and `that` (so `undefined` is
`"undefined"`), finds the first differing code unit with loops specialised to
`String` and `StaticString`, and answers without the normalizer when the strings
are equal, or when the differing units (or the unit that extends a prefix) are
both below U+00C0: those are starters that no normalization changes, so the
order of the code units is the order of the normalized strings. Otherwise it
copies both strings from the last such unit before the difference into the
normalizer, which compares their NFD forms by code unit. So canonically
equivalent strings compare as 0 (`Test262 localeCompare/15.5.4.9_CE.js`), and
accented letters sort beside their base letters instead of after `z`:
`"é".localeCompare("f")` is -1, `"e"` < `"é"` < `"f"`. Ordering of non-equivalent
strings is implementation-defined; plain code-unit order of unaccented text is
unchanged. (The earlier JavaScript prelude's cost was 1,012 ns for 16 ASCII
units; the builtin takes 282 ns, and a 341-unit comparison fell from 4,710 to
750 ns.)

Removing the two JavaScript preludes (`locale_compare.js`, `string_normalize.js`)
also drops their translation from every compile.

## Linking only where reachable

The normalizer is 8.6% of the minimal program, so it is linked only into
programs that can reach `normalize` or `localeCompare`, using the analysis of
docs/regexp-elision.md (`src/feature_use.rs`) with a second feature:

| Feature | Entry-point names | Literal |
| --- | --- | --- |
| RegExp | `RegExp`, `match`, `matchAll`, `search` | regular expression literal |
| Normalizer | `normalize`, `localeCompare` | none |

Both share the triggers that reach any built-in without naming it: `Proxy`,
`getOwnPropertyNames`, `getOwnPropertyDescriptors`, `ownKeys`,
`__lookupGetter__`, `__lookupSetter__`, `eval`, `Function`, `JAWSM`, `__es`
and every `__fs` name; property accesses whose keys are not provably
harmless; reflection outside the permitted shapes; and dynamic code. Soundness
is the same argument as for RegExp: the two functions are non-enumerable
properties of `String.prototype`, reachable only by name, by a computed key,
by reflection that enumerates or computes names, or through dynamic code; no
prelude or runtime code calls them (a test checks the preludes), and the
analysis never needs to see runtime code.

`JavascriptOptions::normalizer` and `--normalizer auto|always|never` (for
`compile` and `run` of JavaScript-mode scripts linked whole) mirror
`--regexp-engine`: `auto` follows the analysis, `never` leaves the tables out
and `normalize` then throws "Unicode normalizer not linked; this is a
Ferroscript bug" instead of trapping on the empty placeholder memory. The
output's WAT starts with `;; Unicode normalizer: linked (Auto)` or `omitted`;
`FERROSCRIPT_NORMALIZER_REASONS=1` prints the reasons. The decision is always
"linked" for

- a runtime that script units link against (its units are not known yet, so
  units get the tables from the shared runtime and carry none of their own:
  `compile --link runtime` of a program calling `normalize` is 7,748 bytes
  against 6,966 for `print(1)`);
- any module that can compile source at run time (`$fs_dynamic_compiler`,
  `fs_dynamic_compile`), where `never` is an error;
- the REPL, whose later cells share the first cell's engines.

## Options considered

All measured as `wasm32-unknown-unknown` modules with the same wrapper
(`normalize_iter`-style character iterators, the same exports, `no_std` and
dlmalloc, stack 64 KiB), release profile with `opt-level = "z"`, LTO, `strip`.
Speeds are the best of seven runs of the same JavaScript through the compiled
runtime on a loaded host, so only ratios are meaningful.

| Option | Unicode | Module | Code | Data | Notes |
| --- | --- | ---: | ---: | ---: | --- |
| `icu_normalizer` 2.3.0, compiled data (chosen) | 17 | 122,829 B | 22,378 | 100,166 | fastest |
| `icu_normalizer` 2.4.0 | 18 | 123,706 B | 22,051 | 101,370 | Unicode 18, not the pinned version |
| `unicode-normalization` 0.1.25 | 17 | 129,825 B | 17,767 | 111,782 | 1.1-2.5x slower on long text |
| Compact packed tables | 17 | not built | not built (est. 6-10 KB) | 18,753 (encoded, round-trip checked) | see "Compact tables" |

With `std` instead of `no_std` plus the `dlmalloc` crate, the ICU4X module is
141,426 bytes: the standard library's panic and formatting machinery cost 18 KB.

Speed on 42-75 K-unit texts that reach the normalizer (ms per 20 calls, ICU4X /
`unicode-normalization`): Vietnamese NFC already 11 / 28, NFD 19 / 28, NFD text
to NFC 27 / 29, CJK NFC 10 / 19, Hangul NFD 18 / 31, Hangul NFD to NFC 40 / 57.
ICU4X is smaller and faster, and it is the library Intl will need, so its
tables can serve collation and locale data later instead of a second copy.

The custom option is described under "Compact tables" at the end. It was not
built: the integrator chose ICU4X, and approved its size for the five Zoo
workloads that link it, because in the browser model the tables live once in the
shared runtime and Intl can share the data later.

## Size and time

`print(1);`, whole module, `compile`, against `agent/regexp-elision`
(the trunk this branch builds on: RegExp omitted, no normalizer). Instruction
counts are `perf stat -e instructions:u`.

| | Bytes | Compile instructions |
| --- | ---: | ---: |
| agent/regexp-elision | 1,423,581 | 7.823 G |
| this branch, normalizer omitted (the default for `print(1)`) | 1,422,128 (-1,453) | 7.812 G (-0.1%) |
| this branch, normalizer linked (`--normalizer always`) | 1,544,574 (+122,446) | |
| this branch, both engines linked | 1,780,779 | |

Loading the two `print(1)` modules (`run x.wasm`, Wasmtime compilation plus
start-up) takes 32.74 G instructions without the tables and 33.16 G with them:
+418 M (+1.3%), about 0.06 s. Each of the 122,829 bytes is accounted for:
100,166 data (ICU4X tries and decomposition tables, borrowed in place), 22,378
code, the rest types, functions and tables. The normalizer's memory starts at 3
pages (192 KiB: the data, a 64 KiB shadow stack, and heap that dlmalloc grows
by whole pages on first use) and exists only when linked; instantiation copies
the data segment. The programs that omit the tables got 1,453 bytes smaller
because the two preludes were larger than the new builtins.

The Zoo workloads (`scripts/perf-gate.py`, against the same reference):

| | Output bytes | Change |
| --- | ---: | ---: |
| minimal | 1,422,128 | -0.1% |
| splay | 1,480,524 | -0.1% |
| raytrace | 1,907,321 | +6.8% |
| richards | 1,854,633 | +7.0% |
| navier-stokes | 1,867,859 | +6.9% |
| deltablue | 1,891,148 | +6.8% |
| crypto | 2,024,992 | +6.4% |

All the instruction counts are within 1.1% of the reference (compile and run;
the run counts are deterministic) and no compile time moves. The five
workloads that grow already link the RegExp engine because the analysis cannot
prove their computed keys (`this.elms[index]`, `x[i + rowSize]`, ... see
docs/regexp-elision.md); those keys are as unprovable for `normalize`, so they
link the tables too. Only the name-specific triggers differ between the
features, and programs that need an engine only for those are rare:

| Test262 core, Annex B and language files (43,405 that parse; harness included, the executor's bootstrap excluded) | Files | Variants |
| --- | ---: | ---: |
| need neither engine | 27,042 | 52,573 |
| RegExp engine only | 1,540 | 3,078 |
| normalizer only | 21 | 42 |
| both | 14,802 | 28,078 |

So the tables are omitted from 65.8% of the files, against 62.3% for the
RegExp engine. The perf gate's size budget (2%) is exceeded by the five Zoo
workloads that link the tables; accepting that is a decision for the
integrator (`--size-budget`), or the encoded tables can shrink (see the
options above), or the analysis can learn to prove numeric keys across
function boundaries, which would help both engines.

## Tests and Test262

- `tests/js/string-normalize.js` covers all four forms for composed and
  decomposed Latin, Vietnamese, Greek, Hangul, compatibility characters,
  astral characters and unpaired surrogates, long strings, many combining
  marks, argument conversion order and errors, and `localeCompare`
  equivalences and ordering. `tests/js/string-locale-compare.js` still passes
  unchanged.
- `src/feature_use.rs` tests: entry points, triggers, independence of the two
  features, no prelude names either feature's entry points, the decision in the
  WAT header, an omitted normalizer reporting "not linked", and dynamic
  compilation forcing it.
- Test262 (shipping configuration): `built-ins/String/prototype/normalize`,
  `localeCompare` and `staging/sm/String` 46 -> 54 of 54 variants (the four
  files `normalize/return-normalized-string*.js` and
  `localeCompare/15.5.4.9_CE.js`); `built-ins/String` and
  `annexB/built-ins/String` 2,714 of 2,755 pass (the same with whole modules,
  `FERROSCRIPT_UNITS=0`, where the analysis decides); the stratified sample
  (`--sample-per-group 1`) 502 of 559 as units and as whole modules. No
  variant that passes in `trunk-status.json` stops passing, and no run printed
  "not linked".

## Remaining costs

- A program that names `normalize` or `localeCompare`, or any shared trigger
  (every Test262 file that includes `propertyHelper.js` names
  `getOwnPropertyNames`), carries 122 KB and loads 1.3% slower.
- Non-ASCII text that is not below the bounds is copied into the normalizer
  once (one store per unit) and, when it changes, copied out once more.
- `localeCompare` on strings that differ at or after an accented letter copies
  and decomposes both tails (about 0.5 us for short words). A sort comparator
  over accented words should pre-normalize its keys.
- Linear memory only grows: the normalizer's high-water mark follows the
  largest string seen, about four bytes per unit for input plus output.

## Compact tables (prototype, not built)

Findings to pick up if whole-module size becomes a priority again. The encoder
and a round-trip check are in `crates/normalizer/compact_tables_prototype.py`
(`python3 -I compact_tables_prototype.py UCD_DIR`, with Unicode 17.0.0's
`UnicodeData.txt` and `CompositionExclusions.txt`). It encodes every mapping and
combining class, decodes them again and asserts they equal the source data. Only
the data was built: there is no Rust or Wasm decoder, so the code size and speed
below are estimates.

### What the data is

Unicode 17 (UnicodeData, not counting Hangul syllables, which are algorithmic):

- 968 characters with a nonzero combining class, in 403 runs (the longest has 37);
- 2,081 canonical decompositions: 1,035 singletons (1,002 are CJK compatibility
  ideographs, U+F900-FAFF and U+2F800-2FA1F, mapping to arbitrary unified ideographs) and 1,046 pairs, of which
  961 are composable and 85 are excluded from composition. The exclusion set
  (`CompositionExclusions.txt`, singletons, and pairs whose first character or
  the character itself has a nonzero class) equals `Full_Composition_Exclusion`
  in `DerivedNormalizationProps.txt` (1,120 characters);
- 3,833 compatibility mappings (5,613 code points): 2,685 to one character,
  which merge into 1,249 runs of consecutive mappings (fullwidth forms,
  circled and mathematical letters), and 1,148 lists of two to eighteen
  characters (U+FDFA);
- 72 distinct second characters in the composable pairs (18 of them astral),
  the smallest U+0300. The first character with a canonical mapping is U+00C0
  and with a compatibility mapping U+00A0: the runtime's pass-through bounds.

### Encoding (18,753 bytes)

| Part | Bytes | Layout |
| --- | ---: | --- |
| mapping stream | 16,153 | 4,478 records in code point order, in groups of 32 |
| group index | 700 | per group: first code point (24 bits) and stream offset (16 bits) |
| combining classes | 1,612 | 403 `u32`: start (18 bits), length - 1 (6 bits, runs split at 64), class (8 bits), sorted |
| second characters | 288 | the 72 sorted second characters as `u32` |

A record is a header byte, kind in the low three bits and the gap from the
previous record's end in the high five (31 escapes to a following LEB128
`gap - 31`; a group's first record takes its code point from the index), then:

| Kind | Meaning | Payload |
| --- | --- | --- |
| 0 | composable pair | first character as zigzag LEB128 delta from the group's previous pair's; index of the second character, one byte |
| 1 | pair excluded from composition | both characters, LEB128 |
| 2 | canonical singleton, BMP target | `u16` |
| 3 | canonical singleton, astral target | 3 bytes |
| 4 | compatibility list | count byte; first character as zigzag delta from the previous compatibility record's first target; the rest as deltas from their predecessor |
| 5 | compatibility singleton | zigzag delta of the target |
| 6 | run of consecutive compatibility singletons | `count - 2` LEB128, then the first target's delta |

Delta state resets at each group, so a lookup is a binary search of the 140
group heads followed by decoding at most 32 records (about 16 on average).
Where the bytes went, starting from absolute LEB128 values with no runs
(21,995 B): delta-coding compatibility targets saved about 2.0 KB, dropping the
count of one-character runs about 1.0 KB, delta-coding the pairs' first
characters about 0.5 KB. The targets of the CJK compatibility ideographs (923
BMP, 112 astral singletons) are close to their entropy, about 14.4 bits each, so
more savings would need a general-purpose compressor, which was not tried: it
needs a decompressor and a decompressed copy in memory.

### What the runtime would need

- **Algorithm** (UAX #15, as `icu_normalizer`'s iterators do): recursive
  decomposition through the pair, singleton and compatibility records and
  algorithmic Hangul; the combining class by binary search over the fixed-width
  runs; canonical ordering of each run of non-starters by class, stable (insertion
  sort up to 16, counting sort beyond, so a thousand combining marks are not
  quadratic); composition with the blocked-character rule, algorithmic Hangul
  L+V+T and the starter-starter pairs (Indic vowel signs), using only composable
  pairs; unpaired surrogates as their own starters. The crate's wrapper, `Sink`,
  `Run`, the exports, the pass-through bounds and every test stay as they are.
- **A composition index**: composition looks pairs up by their parts, the stream
  by the composite. Build a sorted array of 961 (first, second index) to composite
  entries on the first NFC or NFKC call that needs it: 7.7 KB of heap in the
  normalizer's memory, built by binary insertion (estimated 0.2 ms, once) without a
  sort routine. Alternatively store the 961 pairs a second time sorted by parts
  (about 3 KB of data) and keep nothing in the heap.
- **Quick checks** are not needed: the wrapper already detects unchanged text by
  comparing output with the source, and text below the bounds is skipped in the
  runtime. The per-character cost for text with accents would be the group search
  plus decoding, estimated at 100-150 ns a character (not measured), well above
  ICU4X's trie lookups. A small cache of recent lookups by code point would
  recover most of it for ordinary text.
- **Code size**: not measured. `unicode-normalization`'s algorithm and lookup
  code was 17.8 KB with its perfect hashes and ICU4X's 22.4 KB with its generic
  iterators; a purpose-written decoder and composer should be 6-10 KB, so the
  whole module would be about 25-29 KB against 122.8 KB.
- **A generator** for the data (the prototype is the core; add the
  `DerivedNormalizationProps.txt` cross-check of the exclusion set, and emit the
  four parts as one checked-in `.bin` like `src/ecmascript/unicode_*_17.bin`),
  rerun for each Unicode version. ICU4X updates by version bump.
- **Verification** to repeat: the whole `NormalizationTest.txt`, the exhaustive
  checksum (`bf2655fa`, `checksum.js`), the bounds test, the Test262 selections.
  Differential testing against the `icu_normalizer` crate on random strings
  over all of Unicode is cheap and would catch what the fixed files do not.

### Effect

Output bytes of the five Zoo workloads that link the tables would grow by about
1.4-1.6% instead of 6.4-7.0%, and `print(1)` with the tables by 25-29 KB instead
of 122 KB. The costs are a few hundred lines of Rust and a generator to own, a
slower per-character lookup, and giving up the shared ICU4X data Intl may want.
The runtime interface (`fs_norm_*`) does not change, so the swap is local to
`crates/normalizer`. A DSL implementation instead of an engine module would
avoid the copies in and out and keep the tables in the shared runtime's data
segment, but it ties the algorithm to the string representation another lane is
rewriting.
