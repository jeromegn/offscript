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
| Custom packed tables | 17 | not built | not built | 18,753 (encoded tables only) | see below |

With `std` instead of `no_std` plus the `dlmalloc` crate, the ICU4X module is
141,426 bytes: the standard library's panic and formatting machinery cost 18 KB.

Speed on 42-75 K-unit texts that reach the normalizer (ms per 20 calls, ICU4X /
`unicode-normalization`): Vietnamese NFC already 11 / 28, NFD 19 / 28, NFD text
to NFC 27 / 29, CJK NFC 10 / 19, Hangul NFD 18 / 31, Hangul NFD to NFC 40 / 57.
ICU4X is smaller and faster, and it is the library Intl will need, so its
tables can serve collation and locale data later instead of a second copy.

The custom option is the compact table size, measured by an encoder prototype
over the Unicode 17 UCD (`UnicodeData.txt`, `CompositionExclusions.txt`):
canonical and compatibility mappings as delta-coded records with a group index
(16,153 + 700 B), combining classes as 403 fixed-width ranges (1,612 B) and the
72 composition second characters (288 B), 18.8 KB against ICU4X's 100 KB. It
would need a decoder, the canonical ordering and composition algorithm written
in the DSL or Rust (not measured, estimated at 6-10 KB of code) and a lazily
built composition index (about 8 KB of heap). It was not built: the integrator
asked for ICU4X so Intl can share the data, and the tables are paid for only by
programs that use them. If the tables must shrink later, that is the route; the
runtime/engine interface above would not change.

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
