# Encoded data literals: recovery validation

Recovered `eb6783012fae2e07e462d66de77c2d1c8be5e5c5` onto trunk
`c12150767caa1a3bbc87fe15a638b4e2b646c2d2` as `e3acad7b`.
The separate parser/interner optimization and later source-buffer/code-layout
experiments are excluded from this candidate. The encoding and original
measurements are described in [large-scripts.md](large-scripts.md#data-literals).

## Correctness follow-ups

Raw segments retain their classification across REPL cells. Cells carry their
raw offsets alongside their retained data, and reconstruction excludes those
offsets from string deduplication. Final name tables and runtime manifests also
exclude raw segments. The compiler-only REPL regression checks the emitted
name-table offsets over three cells; the runtime regression checks retained
strings, computed property keys, mutation and fresh nested identities.

The dynamic-unit regression compares the encoded literal with ordinary
lowering, including its nested array, then checks nested freshness and reads
the retained values from another dynamically linked unit. It runs both compiler
configurations.

Encoded keys also need the dynamic linker's name-ownership checks. A key can
already be map-local, for example because its text exceeds 64 units. The new
regression reproduced a trap when that key appeared both in an encoded object
and in a string-value instruction: the code-only classifier omitted it from
registration while the encoded object still treated its offset as canonical.

Dynamic units now carry key relocations in a custom section. Their uses can
remain string values; a bare binding/property-key use in Wasm still overrides
that classification. When registration omits a name, the linker tags its
relocated uses in the unit data. The runtime keeps the offset path for normal
keys and uses the existing own-property definition by string for tagged keys.
Immutable cached data stays unchanged; script units are tagged in guest memory
after copying. A cached link record without Wasm still falls back to source
recompilation when the existing conservative name check refuses it.

REPL cells cannot promote keys that earlier cells already hold map-locally.
They reuse known canonical names and otherwise emit tagged raw key text.
A per-compilation symbol cache shares repeated raw key text; a fork retains the
mode but starts a new cache for its new interner.

## Allocation and memory model

Encoding runs once per compilation. Evaluation reads the encoding in one pass,
allocates the objects and arrays required by the literal, and leaves strings as
views into immutable linear-memory data. The cursor is one integer global; it
does not retain GC values. Raw-data classification is bounded by the number of
encoded segments in the compiling module or retained REPL cells.

Name-table builders now accept borrowed iterators. Filtering raw segments no
longer copies every remaining name's UTF-16 payload into a temporary vector.
The unoptimized name table reserves its final buffer and writes fixed byte
arrays directly, removing per-entry temporary vectors. Sorting still allocates
a vector of borrowed name references; the hash index and serialized tables
remain necessary outputs. Filtered iterators require an extra counting pass
for exact allocation. Owned runtime name snapshots, REPL data snapshots and
unit-data emission still copy data where their independent lifetimes require
it. No new resident-memory or instruction-count benchmark was run for these
follow-ups; the historical measurements are not measurements of this recovery.

The correctness fallback adds exactly four bytes of UTF-16 length per encoded
member, a key-tag branch during construction, eight bytes of relocation
metadata per encoded member in dynamic Wasm, and a compiler-only vector of key
positions. The ordinary dynamic link path does not scan relocations or hash
key text. Only omitted names use the existing string-key allocation/lookup
path. REPL raw key text lasts as long as its retained cell data; its symbol
cache ends with compilation. These costs must be included in later size and
performance comparisons.

## Focused checks on 2026-10-31

All commands ran in the fresh `recovery-data-literals` worktree with:

```sh
export FERROSCRIPT_AGENT_BUILD_SLOTS=1 CARGO_BUILD_JOBS=2
export FERROSCRIPT_AGENT_UNIT_SLOTS=1 RUST_TEST_THREADS=2
export FERROSCRIPT_AGENT_TEST_SLOTS=1 FERROSCRIPT_AGENT_TEST_JOBS=2
export FERROSCRIPT_AGENT_TEST_MEMORY_MAX=4G
```

```sh
scripts/agent-cargo.sh test --lib -- literals
scripts/agent-cargo.sh test --lib -- value_names
FERROSCRIPT_JS_VARIANTS=default,unoptimized FERROSCRIPT_JS_THREADS=2 \
  scripts/agent-cargo.sh test --test js_regressions -- data-literals json
scripts/agent-cargo.sh test --test repl -- encoded_data_literals
scripts/agents.py check --path . --base test262/trunk
git diff --check
```

The key-fallback library selection passes three tests, including both compiler
configurations, compact and dictionary objects, first/middle/last tagged keys,
duplicates, nested freshness, descriptors, mutation and inherited-setter
avoidance. The classifier regression passes and the JavaScript selection
passes twelve cases. Logs are `/tmp/recovery-data-literals-fallback-unit-final.log`,
`/tmp/recovery-data-literals-value-names.log` and
`/tmp/recovery-data-literals-fallback-js.log`.

The long map-local REPL regression passes. Final full REPL validation is pending
the prerequisite construction-site ownership repair
`683fee2d216359e409319af919c15c63c53abb4b`. The lifetime test's initial
`new Error` guard exposed that inherited missing-import issue. Broad Test262
and the normal merge/performance gates remain required before integration.

## Inherited REPL limitation

The pre-encoding CLI `/tmp/ct/bin/l4-base` and the recovery both fail when a
later cell first introduces a direct name for a previously map-local property.
For the exact observed two-cell reproduction, generate the first input line
by replacing `VALUES` with the comma-separated integers 0 through 299:

```js
var encoded = ({ text: 'retained-é', list: [VALUES], nested: { value: -0 } }); var saved = encoded; console.log(encoded.text, encoded.list[299]);
var keyed = {}; keyed[encoded.text] = 7; encoded.list[0] = 'changed'; console.log(encoded === saved, keyed['retained-é'], Object.is(encoded.nested.value, -0));
```

Both print `retained-é 299`, then report `Cannot read property of null or
undefined` in the second cell. Recovery evidence is
`/tmp/recovery-data-literals-fallback-repl.log`. The lifetime regression
establishes and validates `nested.value` in the first cell so it tests retained
values and freshness; general REPL name promotion is not claimed fixed here.
