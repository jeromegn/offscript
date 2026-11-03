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

Paired output-size measurements against the saved `c1215076` release CLI:

| Whole-module fixture | Reference Wasm | Recovery Wasm | Change |
| --- | ---: | ---: | ---: |
| `print(1)` | 939,116 B | 939,216 B | +100 B (+0.011%) |
| Object with 300 distinct string members | 950,805 B | 958,435 B | +7,630 B (+0.80%) |

The candidate CLI uses the test262 Cargo profile; these are emitted Wasm sizes,
not runtime speed or resident-memory measurements. Exact sources, CLI hashes,
commands, and artifact hashes are under `/tmp/recovery-data-literals-size/`,
with the comparison in `results.json`. New key/name metadata accounts for
additional large-fixture storage; an allocation reduction alone does not
establish lower total memory.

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
scripts/agent-cargo.sh test --test repl
scripts/agents.py check --path . --base test262/trunk
git diff --check
```

The key-fallback library selection passes four tests, including both compiler
configurations, compact and dictionary objects, first/middle/last tagged keys,
duplicates, nested freshness, descriptors, mutation and inherited-setter
avoidance. Direct ScriptUnit linking additionally verifies immutable cached
bytes and conservative cached-record refusal followed by source recompilation
after map-local state already exists. The classifier regression passes and the
JavaScript selection passes twelve cases. Logs are `/tmp/recovery-data-literals-linked-unit-final.log`,
`/tmp/recovery-data-literals-value-names.log` and
`/tmp/recovery-data-literals-fallback-js.log`.

The prerequisite construction-site ownership repair
`683fee2d216359e409319af919c15c63c53abb4b` was merged with its original ancestry
as `9ace2370`. All six REPL tests pass, including the two encoded-data cases
and the prerequisite's constructor/import coverage; log
`/tmp/recovery-data-literals-repl-all.log`. A cold and second-visit page/cache
smoke check also produces identical output for reference and candidate; its
sources and command/output JSON are under `/tmp/recovery-data-literals-linked/`.
This repeat check does not itself prove which individual cache entries hit.
The CLI builds, and branch/path and whitespace checks pass. Broad Test262 and
the normal merge/performance gates remain required before integration.

## Integration onto trunk `0a558233` (2026-11-03)

The branch was rebased from `683fee2d` (original head `56b8727c`, pinned
at `refs/backup/agent-recovery-data-literals-56b8727c`) onto trunk, under
which lazy compilation (deferred batches, their native cache, canonical
names established before user code), position-independent script units
and the Bowser page integration had landed. Conflicts:

- `vendor/jawsm/src/lib.rs`: trunk emits data addresses through
  `WatModule::data_address`, which keeps them symbolic in
  position-independent units; the encoding's address does too.
- `src/lookups.rs`: trunk's `lazy_string_index` (spare index capacity for
  lazy top units) took a slice; it and `string_index` now take the
  borrowed, filtered iterator and count the names once.
- `src/dynamic.rs`: trunk links dynamic units, lazy batches and native
  batch hits through `link_unit_with_hashed_names`, which decides map-local
  omissions itself; tagging moved there, into the store's copy of the data,
  from the unit's key relocations. `link_script_unit` tags as before.
- `src/units.rs`: dynamic units and lazy batches share the relocation
  section's emission. `tests/repl.rs` keeps trunk's and the branch's tests.

Paths trunk added since the branch was written:

- Lazy batches registered every data segment past their start as a name,
  an encoding included; they now leave raw data out and carry the key
  relocations. Their keys are names the initial unit made canonical
  (`lazy::script_static_names` collects literal property names), so a
  deferred literal's key is an existing name, recorded as a dependency of
  a native batch. A native record cannot tag (it keeps no relocations), so
  its value offsets leave out names used only as encoded keys: such a name
  hitting the interned filter refuses the record, as a bare key does.
- Position-independent units: the linker resolves each unit name to an
  existing canonical address or the unit's own copy, so an encoded key
  cannot hold an address. Keys among the unit's names hold their index
  (bit 1); the linker writes one word per unit name after the unit's data,
  with bit 0 for a new name left map-local, and `$fs_data_literal_keyed`
  reads keys through it. See
  [position-independent-script-cache.md](position-independent-script-cache.md).
- Program and page units (eager prefixes, Browser variant) keep absolute
  keys. `call_protocol::direct_targets` skips raw segments. A key at an
  unaligned offset (none is placed so) leaves the literal ordinary, since
  the runtime reads its low two bits as tags.

New tests: an independent unit linked into two realms (an existing name at
a realm-specific address, a new name, a runtime name, a map-local key with
an inherited setter; disabling the table's tag makes it fail); deferred
literals against eager compilation in both configurations at 1-byte and
64-KiB batches, then restored from the native cache in another store
(2 hits, 0 translations); a page unit's deferred handler after an eager
prefix, and the same page's Browser-variant compilation.

### Gates

Release builds of the branch and trunk, CPUs 12 and 13, idle apart from
other agents. `scripts/perf-gate.py --repetitions 1` against trunk
`0a558233`: every row passes; Zoo instructions within ±0.003%, compile
instructions -0.07% to -0.12%, outputs +225 bytes (the keyed entry and
table read), scores -2.8% to +6.2% (one repetition).

`scripts/bench.py page` (cached YouTube visit, one core, median of five):

| | trunk `0a558233` | branch |
| --- | ---: | ---: |
| full page, instructions | 550.7 M | 513.5 M (-6.8%) |
| external scripts only | 279.5 M | 276.1 M |
| inline scripts (difference) | 271.2 M | 237.4 M (-12.5%) |
| anonymous MiB after the scripts | 45.6 | 42.5 |
| full page, wall (median) | 86 ms | 81 ms |
| first visit, instructions / wall / peak RSS | 227.65 G / 21.7 s / 941 MiB | 227.48 G / 21.6 s / 936 MiB |

File-backed RSS differed between the two series by about 30 MiB even for
variants without inline scripts, so peak RSS is not compared there.

Literal-heavy scripts (`perf stat -e instructions:u`, five warm runs,
generated: a 3,000-key configuration object, a 5,000-row table of
six-key objects, a 300-member object built 20,000 times):

| | trunk | branch | unit data (inline) | peak RSS MiB |
| --- | ---: | ---: | ---: | ---: |
| config, linked unit | 85.7 M | 58.9 M | | 29.6 to 26.4 |
| config, inline | 209.9 M | 188.7 M | 234,328 to 196,116 B | 70.0 to 68.3 |
| table, linked unit | 112.6 M | 81.2 M | | 31.2 to 30.0 |
| table, inline | 479.9 M | 439.8 M | 987,044 to 660,064 B | 83.4 to 81.1 |
| repeat, linked unit | 12,818 M | 1,344 M | | 29.1 to 28.4 |
| repeat, inline | 12,905 M | 1,433 M | 8,980 to 9,128 B | 66.9 to 66.9 |
| shim + YouTube inline scripts | 315.1 M | 263.9 M | 1,570,792 to 1,540,640 B | 78.6 to 75.4 |

Memory: an inline unit's data, which the store keeps, is smaller except
for small keys used once (`repeat`: +1.6%, eight bytes of key and length
per member against the key's quoted text). A linked unit's Wasm grows when
many distinct keys are used once: `lit-config` 241,543 to 275,310 bytes
(+14%), `inline0.js` 1,262,056 to 1,282,946 (+1.7%), because each key is a
unit name with its table and index entries (24 bytes) where the JSON text
held it once; JSON.parse registered the same keys as run-time names when
the literal ran, so resident memory is lower in every row above. Repeated
keys shrink it (`lit-table` 993,283 to 666,254).

Correctness, at `1ac12aa9` (test262 profile, four or fewer test threads):
`scripts/agent-cargo.sh test --lib --test js_regressions --test pipeline
--test retained --test buffers --test modules --test cli --test benchmark`
with `FERROSCRIPT_JS_VARIANTS=default,unoptimized` passed: 244 library
tests plus 16 run alone (14 ignored), 512 JavaScript cases, and 9, 6, 5,
20, 12 and 4 in the other binaries. Test262 in the shipping configuration
(`FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`), every one of the 91,698 variants:
91,595 pass, 87 runtime failures, 8 crashes, 8 unsupported, each status
the same as trunk's ledger (`trunk-status.json` at `0a558233`); the same
run at the `a72f8830` base matched too. With `FERROSCRIPT_LAZY=1
FERROSCRIPT_LAZY_STATS=1` over `language`, `built-ins/JSON` and
`built-ins/RegExp/property-escapes` (whose generated tests build large
literal arrays), 45,148 variants: 45,091 pass and every status matches the
ledger; 1,291 of 1,297 batch processes deferred functions and 51,756
batches compiled at run time, none failed, no stderr was truncated.

The REPL limitation below is unchanged.

## Inherited REPL limitation

The saved `c1215076` reference CLI, pre-encoding CLI `/tmp/ct/bin/l4-base`, and
the recovery all fail when a
later cell first introduces a direct name for a previously map-local property.
For the exact observed two-cell reproduction, generate the first input line
by replacing `VALUES` with the comma-separated integers 0 through 299:

```js
var encoded = ({ text: 'retained-é', list: [VALUES], nested: { value: -0 } }); var saved = encoded; console.log(encoded.text, encoded.list[299]);
var keyed = {}; keyed[encoded.text] = 7; encoded.list[0] = 'changed'; console.log(encoded === saved, keyed['retained-é'], Object.is(encoded.nested.value, -0));
```

Both print `retained-é 299`, then report `Cannot read property of null or
undefined` in the second cell. Full input is
`/tmp/recovery-data-literals-repl-inherited.stdin` (SHA-256
`8d90b3051f69e089b4a1517a977c55f1ae5345443c659e09871ac176a5731836`).
Exact commands, binary hashes, exit statuses, and output are recorded in
`/tmp/recovery-data-literals-repl-inherited-{c121,old,candidate}.json`.
The saved reference binary SHA-256 is
`06083b28993cdf3f8c1ca20be9cac045703c2c3f8af15a8e556c12a482c8004d`.
The lifetime regression
establishes and validates `nested.value` in the first cell so it tests retained
values and freshness; general REPL name promotion is not claimed fixed here.
