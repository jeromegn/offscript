# Runtime built-ins on application workloads

Lane: rt-builtins. Branch `agent/rt-builtins`, from main `7884bcd2`; every
number below is against `7884bcd2` (main has since moved). On the
app workloads V8's interpreter (`node --jitless`) ran 1.2-2x faster than
Ferroscript's native code. This lane found which built-in operations explain
the gap on app-objects, app-vdom, app-templating and app-text, and made the
widest-margin ones cheaper.

Every count is user-space instructions (`perf stat -e instructions:u`,
`taskset -c 14`), release builds (`scripts/agent-cargo.sh rustc --release
--bin ferroscript`), plain `ferroscript run` with a warmed cache directory
per binary. Workload rows are `NAME.n.js` minus `NAME.0.js` from
`/data/ferro-agents/shared-bench/wl`. Per-operation rows are instructions
per iteration of `for (var i = 0; i < n; i++) { BODY }` inside a function
(N iterations minus zero), minus the same loop with `t = i`. V8 is
node v26.13.0 `--jitless`, QuickJS is quickjs-ng (Bowser build).

## Method

1. Each workload's `run` was split into its numbered sections (one variant
   per section, the others commented out) and every section was counted on
   all three engines, so that the comparison names the code where
   Ferroscript is behind, not just where time goes.
2. Profiles with call chains (`perf record --call-graph fp --user-callchains`;
   Cranelift keeps frame pointers) attribute each sample to the runtime
   entry that user code called, and through `fs_call_scalar*` to the
   built-in. That groups helpers (`fs_string_hash`, `fs_compact_slot`,
   `propertymap_get`, ...) under the JavaScript operation that drove them.
   Bare `wasm[0]::function[N]` frames are the RegExp engine module.
3. Micro-loops of each top operation were counted on the three engines.

## Where the time went (main `7884bcd2`)

Share of each workload's instructions by operation (inclusive of the
runtime functions the operation calls; callbacks and loop bodies are user
code), and the representative operation's cost:

| Workload | Operation | Share | Ferroscript | V8 jitless | QuickJS |
| --- | --- | ---: | ---: | ---: | ---: |
| app-objects | `+` building strings (`e.id + e.type`, `'k' + n`) | 15.4% | 1,041 / 1,105 | 302 / 471 | 831 / 963 |
| app-objects | computed-key get/set/in/delete (`dict['k' + n] = i`, `freq[w]`) | 15.4% | 3,103 | 885 | 1,720 |
| app-objects | named reads on mixed shapes (misses, polymorphic sites) | 14.6% | (not a built-in) | | |
| app-objects | for-in, `Object.keys` (deep clone/equal) | 6.7% | 3,821 / 2,465 | 887 / 264 | 8,291 / 5,748 |
| app-vdom | for-in, `Object.keys` (prop diffing, style text) | 11.3% | 3,821 / 2,465 | 887 / 264 | 8,291 / 5,748 |
| app-vdom | `Object.assign({}, props, {children})`, spread, rest | 9.6% | 30,469 / 7,816 / 7,563 | 1,965 / 411 / 1,415 | 8,209 / 6,048 / 6,005 |
| app-vdom | computed-key get/set/in (`attrs[name]`, `k in props`) | 7.8% | 522 | 245 | 461 |
| app-templating | `replace(re, fn)` (escapeHtml, format, case helpers) | 34.8% | 11,701 / 6,242 | 4,122 / 1,834 | 21,271 / 14,376 |
| app-templating | computed-key get (`compiled[tpl]`, a 400-unit template) | 15.8% | 33,078 | 133 | 298 |
| app-templating | `+` and template literals | 6.1% | 848 | 155 | 506 |
| app-text | RegExp `replace` | 32.0% | 27,208 (format) | 11,369 | 46,314 |
| app-text | RegExp `exec`/`match`/`split` (mostly the engine) | 18.6% | 3,132 (exec) | 1,545 | 3,050 |
| app-text | string methods (split, indexOf, trim, case) | 12.7% | 2,514 (split) | 1,804 | 3,179 |
| app-text | computed-key get/set (`freq[m[0]]`) | 8.7% | 2,337 | 749 | 1,905 |

Pairs are the operations in the same order: `e.id + e.type` / `'k' + i`;
`for-in` counting a 5-key object / `Object.keys` of it; assign / spread /
rest of a 5-key object; replace with one match / without a match. The
remainder of each workload is user code (10-14%), calls and method reads
(10-14%), GC (3-11%) and other runtime (comparisons, literals, numbers).

The widest margins against both other engines were `Object.assign` (15x V8,
3.7x QuickJS), a long string reused as a key (250x V8, 110x QuickJS),
spread/rest, and `replace` with a function; for-in, `Object.keys` and
string + number were behind V8 by 2-9x.

## Changes

One commit per operation, each with a `tests/js` regression whose expected
output comes from node.

### 1. A string's hash is cached in the String (`0f1ef985`)

Computed-key lookups, interner probes and Map/Set keys hashed a String's
units (FNV-1a) on every use; `compiled[tpl]` hashed a 400-unit template
twice per row. The shipping String is a 12-byte header plus four 4-byte
fields, rounded to 32 bytes, so a fifth i32 field fits without growing it
(`src/string_lengths.rs` adds it with the length box, and replaces the body
of `fs_string_hash`; the computation is `fs_string_hash_units`). 0 means not
computed; a true hash of 0 is recomputed. Units never change (flattening
and ownership transfer replace `data`/`info` with the same units), so the
cache needs no invalidation. The unoptimized configuration is unchanged.

### 2. Object.assign, spread and rest copy compact sources by slot (`add98854`)

Both snapshotted every key as a String, then per key looked up its
descriptor by String, read it by String and stored through `Reflect.set`
(assign) or a String-keyed define (spread, rest). For a plain Object whose
keys all sit in its compact shape (no symbols, no integer-like names, which
OwnPropertyKeys lists first) the copy now reads slot i for key i:

- The shape is immutable and a map never returns to an earlier shape, so
  while the source still has the snapshot's shape, slot i is key i with the
  snapshot's attributes. Getters run in key order; if one (or a target
  setter) changes the source's shape, the remaining keys take the general
  per-key check (`fs_is_own_enumerable_string`, Get, Set) by name.
- Assign stores by name: an existing writable data slot of a compact
  target, or a new property when no object on the target's chain has the
  name (`fs_plain_chain_lacks`, using the maps' absence filters);
  everything else is `Reflect.set` as before, throwing on failure.
- An empty, extensible plain target adopts a source shape without
  attributes and a copy of its values (one spare slot); assign does so only
  when no prototype has any of the names. The copy owns its values array.

| Operation (5-key source) | Before | After | V8 jitless | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| `Object.assign({}, o, {w: i})` | 30,469 | 3,310 | 1,965 | 8,209 |
| `{...o, w: 1}` | 7,816 | 935 | 411 | 6,048 |
| `var {id, type, ...r} = o` | 7,563 | 2,726 | 1,415 | 6,005 |

### 3. Compact shapes share their enumerable names (`b1c81bed`)

`Object.keys` and for-in rebuilt the key Strings of a plain Object (one
reverse name lookup each) and checked them for integer order on every
call, and for-in listed every prototype's enumerable names (allocating an
array for `Object.prototype`'s dictionary) only to test for emptiness.

- The ordered own enumerable names of a compact shape are made once and
  kept by shape id. Shapes are immutable and ids are never reused, so an
  entry never goes stale. The cache holds at most 8,192 names in all
  (each entry costs its length plus one); past that, names are made per
  call as before. Only readers that do not write the array use it:
  `Object.keys` copies it into its result, for-in's own-keys strategy
  only reads it.
- for-in asks each prototype whether it has an own enumerable name
  without making names for plain Objects.

| Operation (5 keys) | Before | After | V8 jitless | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| `Object.keys(o)` | 2,465 | 821 | 264 | 5,748 |
| for-in, counting | 3,821 | 1,384 | 887 | 8,291 |
| for-in, `c[k] = o[k]` into `{}` | 12,477 | 9,272 | 2,356 | 15,747 |
| `o[ks[i & 7]]`, keys from `Object.keys` | 522 | 391 | 245 | 461 |

### 4. Global replace with a function builds no match arrays (`1f115ea5`)

For a RegExp with the builtin exec, the g flag and no named groups,
`replace(re, fn)` made a full match array per match (elements, `index`,
`input`, `groups`), read each back through generic property reads (which
also materialized the arrays' property maps), and copied the subject into
a builder even without a match. The arrays are unobservable, so
`fs_regexp_replace_global_function` keeps each match's capture bounds,
calls the function from them after every match is found (as before), and
returns the subject itself when nothing matched.

### 5. RegExp objects get their lastIndex entry directly (`d539741e`)

Every evaluation of a regular expression literal created an empty compact
object, materialized it and inserted `lastIndex` through the general
`propertymap_set`. The one-entry entries map (with a one-slot array instead
of four) is now built directly; it is the same form, with `lastIndex`
first, that `fs_regexp_fast_bits` and `fs_regexp_last_index_cell` expect.

| Operation | Before | After 4 | After 5 | V8 jitless | QuickJS |
| --- | ---: | ---: | ---: | ---: | ---: |
| `s.replace(/[&<>]/g, fn)`, one match | 11,701 | 8,656 | 8,210 | 4,122 | 21,271 |
| the same without a match | 6,242 | 4,769 | 4,322 | 1,834 | 14,376 |
| `{key}` format replace, 2 groups, 3 matches | 27,208 | 17,635 | 17,189 | 11,369 | 46,314 |

### 6. An equal lookup String can become a map-local key (`87127e3f`)

A key the map interns itself (longer than 64 units or past the runtime
name budget) is stored compacted, so a lookup with the String it came from,
or any equal String, compared every unit (6% of app-templating after
change 1). When that comparison succeeds for a String of at least 16 units
whose backing holds at most twice its units plus eight, the String becomes
the entry's key, and later lookups with it compare by identity. A small
view of a large text never qualifies, so an interned key still retains at
most about twice its units (docs/strings.md bounds append buffers at 1.5x
and views at 4x).

| Operation | Before | After 1 | After 6 | V8 jitless | QuickJS |
| --- | ---: | ---: | ---: | ---: | ---: |
| `o[key]`, a 400-unit String key | 33,078 | 11,343 | 1,696 | 133 | 298 |

### 7. string + int32 writes the digits into the result (`8abb66cf`)

`text + n` and `n + text` made the Number's decimal string (an array and a
String) and then allocated the concatenation. For an int32 below 10^9 and
a text under 48 units, `fs_concat_number` writes the digits straight into
the result with `fs_string_concat`'s choices (exact or padded allocation,
ownership, appending in place to an owner's spare capacity); other numbers
take the general conversion with the same Number. `add`'s result contract
check (`src/addition_pairs.rs`) admits the new String producer.

| Operation | Before | After | V8 jitless | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| `'k' + i` | 1,105 | 660 | 471 | 963 |
| `e.id + e.type` (number + string) | 1,041 | 761 | 302 | 831 |
| `i + 'click'` | 1,217 | 757 | 532 | 998 |
| `'x' + (i + 0.5)` (general path) | 2,793 | 2,809 | 847 | 2,204 |

## Workloads

Instructions (G, N minus 0), main `7884bcd2` against the branch head
(`52be5e3a`):

| Workload | Before | After | Change | V8 jitless |
| --- | ---: | ---: | ---: | ---: |
| app-objects | 12.761 | 11.549 | -9.5% | 5.705 |
| app-vdom | 12.762 | 9.919 | -22.3% | 6.586 |
| app-templating | 13.481 | 10.843 | -19.6% | 6.008 |
| app-text | 10.489 | 10.194 | -2.8% | 7.155 |
| zoo-richards | 7.809 | 7.809 | 0.0% | 8.863 |
| tooling-acorn | 12.374 | 12.201 | -1.4% | 9.017 |

By change (instructions): 1 templating -7.8%, vdom -4.3%, objects -1.2%;
2 vdom -9.5%; 3 vdom -10.1%, objects -3.6%; 4 and 5 templating -9.2%,
text -2.9%; 6 templating -3.9%; 7 objects -4.8%. Change 7 measured app-text
+0.5% (+50 M): its sections sum to +12 M and the difference is in the
collector (the minor and full collection functions' periods change, the
mutator's do not), from a different allocation volume.

Cycles (G, N minus 0), two alternating runs each on CPU 14 of a quiet host:

| Workload | Before | After | Change | V8 jitless |
| --- | ---: | ---: | ---: | ---: |
| app-objects | 3.27 / 3.07 | 2.74 / 2.74 | -13% | 1.52 |
| app-vdom | 3.17 / 3.20 | 2.48 / 2.49 | -22% | 1.75 |
| app-templating | 3.86 / 3.83 | 3.15 / 3.13 | -18% | 1.94 |
| app-text | 2.73 / 2.68 | 2.61 / 2.62 | -3% | 2.27 |
| zoo-richards | 1.97 / 1.90 | 1.92 / 1.95 | 0% (noise) | 2.10 |
| tooling-acorn | 3.74 / 3.70 | 3.60 / 3.60 | -3% | 3.08 |

Runtime size: the script runtime's Wasm grows from 1,622,890 to 1,628,288
bytes (+5,398, +0.33%) and its compiled `.cwasm` from 12,205,400 to
12,250,624 bytes (+0.37%).

Memory: change 1 adds no bytes to shipping Strings (the field fills
existing padding). Change 3 retains at most 8,192 name Strings and their
per-shape arrays. Change 6 lets an interned key hold a String with up to
twice its units. Change 2 gives adopted copies one spare value slot.

## Checks

At `52be5e3a` (the head):

- `scripts/agent-cargo.sh test --test js_regressions`: 673 passed, 0 failed.
- `scripts/agent-cargo.sh test --lib`: 477 passed, 0 failed, 22 ignored.
- `tier0_js_corpus` (threshold 2, `default,unoptimized`, encode check):
  1,346 cases, failures=0.
- `tier0_independent_js_corpus` (threshold inf): 1,346 cases, 0 unchanged
  off failures, 0 regressions.
- `python3 scripts/agents.py check --path .`: clean.

The first run of the tier 0 corpora, at `8abb66cf`, failed 6 cases (three
scripts in both settings): the function-replace path of change 4 read a
lazily compiled RegExp's group count before its program existed.
`52be5e3a` materializes the record first. Test262 was not run (not
requested).

## Tried and not kept, and what is left

- Per-unit copies cost about 18 instructions each in Wasm GC (two bounds
  checks and two heap-range checks per byte), and `array.new` zero-fills
  through a `memory.fill` libcall (about 35 instructions with `memset`) even
  for a few bytes: `s + s2` of short strings is still 839 against V8's 155.
  The lever is in Wasmtime's lowering (inline zeroing of small fresh arrays,
  which a fresh object's 8-byte-rounded size allows), not in the runtime; a
  narrow concat fast path was already rejected by measurement.
- `fs_regexp_prototype_intact` (about 500 instructions) runs once per RegExp
  operation; an epoch would need a hook in every in-place Property write.
- `re.exec` match arrays: 3,132 against 1,545, mostly seven allocations
  (array, elements, substring, Number, property map, values) and three
  shape transitions; a cached final shape for match arrays would remove the
  transitions.
- Computed-key stores and reads with fresh Strings into dictionaries
  (`dict['k' + n] = i` 2,680, `freq[w]` 2,157 against 885 and 749): the
  cost is spread over six layers (key conversion, two name indexes, the
  identity cache, `get_own_property`, the dictionary index).
- for-in copying into an empty object (`c[k] = o[k]`, 9,272 against 2,356):
  each store with a String key resolves the name and transitions the shape.
- app-text is dominated by the RegExp engine (37% of its instructions).
- app-objects section 1 (named reads that miss on many shapes, 2.5 G behind
  V8) is inline-cache work, outside this lane.

## Round 2 (from `5efd17bb`)

Baselines are `5efd17bb` (round 1 merged with main's tier 0 capture
slots, `c2dbd270`), with the same method, and the survey adds app-functional,
app-json, app-mapset and app-classes.

### Survey

Instructions (G, N minus 0) at `5efd17bb`:

| Workload | Ferroscript | V8 jitless | QuickJS |
| --- | ---: | ---: | ---: |
| app-objects | 11.549 | 5.700 | 13.557 |
| app-vdom | 9.919 | 6.585 | 20.910 |
| app-templating | 10.846 | 6.001 | 16.353 |
| app-text | 10.194 | 7.146 | 18.897 |
| app-functional | 16.255 | 9.986 | 28.464 |
| app-json | 35.849 | 13.106 | 27.810 |
| app-mapset | 15.213 | 5.523 | 26.328 |
| app-classes | 11.923 | 8.017 | 14.225 |

Top operations (share of the workload; per-operation instructions or, for
JSON, per call on app-json's 1 MB document):

| Workload | Operation | Share | Ferroscript | V8 jitless | QuickJS |
| --- | --- | ---: | ---: | ---: | ---: |
| app-json | `JSON.stringify(parsed, replacer)` | 38.6% | 692 M | 112 M | 358 M |
| app-json | `JSON.parse(text, reviver)` | 32.7% | 587 M | 370 M | 375 M |
| app-json | `JSON.stringify(data)` (a `toJSON` per record) | 14.9% | 266 M | 45 M | 261 M |
| app-json | `JSON.parse(text)` | 6.4% | 114 M | 64 M | 163 M |
| app-mapset | Map/Set methods and iterators | 26% | LRU eviction 8,406; `map.set/get` 2,198 | 2,625; 687 | 7,532; 1,649 |
| app-mapset | closure variable reads (`get_variable`, not a built-in) | 14.4% | | | |
| app-functional | array spread `[...a, x]` (8) / `f(...args)` | 18.2% | 5,452 / 3,300 | 709 / 308 | 6,809 / 5,063 |
| app-functional | `[...new Set(a)]` (8) | | 15,379 | 1,912 | 18,322 |
| app-functional | `sort`, `reduce`, `map` with callbacks | 8% | sort of 8: 7,449; map of 4: 2,466 | 6,451; 1,337 | 21,098; 8,844 |
| app-text | `re.exec` match arrays | 18.6% | 3,134 | 1,612 | 3,050 |
| app-text, app-objects | computed-key store into a dictionary | 9-15% | `dict['k' + n] = i` 2,680; `freq[w]` 2,157 | 830; 780 | 1,720; 1,905 |
| app-vdom, app-objects | for-in copying into `{}` (5 keys) | | 9,272 | 2,356 | 15,747 |
| all | short `s + s2` | | 839 | 155 | 506 |

JSON is the widest gap: V8 runs `stringify` with a replacer function, and
`parse` with a reviver, natively, while Ferroscript runs both in the
`json.js` prelude (native writing covers only plain subtrees).

### Changes

1. **Array spread appends in one resize (`6f2d59fe`).** When `[...a]`'s
   iterator is the Array's own values iterator with the intrinsic `next`
   and its holes read as undefined without running code
   (`fs_array_plain_hole_safe`), no code can run between steps and the
   length cannot change, so all values are appended with one resize
   (holes as undefined, numeric storage boxed).
   `[...a, x]` (8) 5,452 -> 2,090, `[...a, ...b]` 6,624 -> 3,553,
   `f(...args)` 3,300 -> 2,250. app-functional -8.0%.
2. **RegExp match arrays get their final shape at once (`b4ae70c9`).** The
   shape that defining index, input and groups reaches from an empty map
   is always the same; the first match array records it and later ones
   (without the d flag) get it with a three-slot values array. `exec`
   3,134 -> 2,844, two-group `exec` 4,504 -> 4,153, `match` 5,204 -> 4,854.
3. **Dictionary stores replace an existing property in place
   (`c8d5878c`).** An existing writable data property of a plain,
   non-global entries-form map is found with `fs_dictionary_index` and
   updated in its record, instead of through `get_own_property`'s general
   dispatch. `dict['k' + n] = i` 2,680 -> 2,353, `freq[w]` 2,157 -> 1,829.
4. **Map and Set cursors skip the deleted prefix (`f5a03836`).** A
   collection table records the position before which every entry is
   deleted (advanced when its first live entry is removed, reset when the
   table is rebuilt or cleared), and a cursor starts there: queues and LRU
   caches no longer make every new iterator skip all past evictions. LRU
   eviction (200 entries) 8,406 -> 3,174, a Set used as a queue 7,142 ->
   3,963. app-mapset -8.4%.

### Workloads

Instructions (G), `5efd17bb` against `f5a03836`:

| Workload | Before | After | Change |
| --- | ---: | ---: | ---: |
| app-objects | 11.549 | 11.535 | -0.1% |
| app-vdom | 9.919 | 9.919 | 0.0% |
| app-templating | 10.846 | 10.846 | 0.0% |
| app-text | 10.194 | 9.885 | -3.0% |
| app-functional | 16.255 | 14.963 | -7.9% |
| app-json | 35.849 | 35.849 | 0.0% |
| app-mapset | 15.213 | 13.706 | -9.9% |
| app-classes | 11.923 | 11.924 | 0.0% |
| zoo-richards | 7.809 | 7.809 | 0.0% |
| tooling-acorn | 12.201 | 12.201 | 0.0% |

Cycles (G), two alternating runs on CPU 14 of a quiet host:

| Workload | Before | After | Change |
| --- | ---: | ---: | ---: |
| app-objects | 2.70 / 2.72 | 2.67 / 2.67 | -1.5% |
| app-vdom | 2.46 / 2.46 | 2.41 / 2.42 | -1.9% |
| app-templating | 3.09 / 3.09 | 3.08 / 3.05 | -0.7% |
| app-text | 2.64 / 2.63 | 2.47 / 2.43 | -7.0% |
| app-functional | 4.12 / 4.07 | 3.85 / 3.80 | -6.6% |
| app-json | 9.23 / 9.21 | 9.17 / 9.25 | 0% |
| app-mapset | 3.57 / 3.59 | 3.20 / 3.25 | -9.9% |
| app-classes | 2.96 / 2.97 | 2.93 / 2.93 | -1.1% |
| zoo-richards | 1.95 / 1.97 | 1.93 / 1.96 | 0% |
| tooling-acorn | 3.57 / 3.55 | 3.57 / 3.59 | 0% (noise) |

### Checks

At `f5a03836`: `FERROSCRIPT_JS_VARIANTS=default,unoptimized` js_regressions
1,356 passed, 0 failed; `--lib` 477 passed, 0 failed, 22 ignored;
`tier0_js_corpus` (threshold 2, both variants, encode check) 1,356 cases,
failures=0; `tier0_independent_js_corpus` (threshold inf) 1,356 cases, 0
regressions. `tier0_js_corpus` also ran at `b4ae70c9` (after the two RegExp
and spread commits): 1,352 cases, failures=0.

Runtime size: the script runtime's Wasm 1,628,306 -> 1,629,486 bytes
(+0.07%), its `.cwasm` 12,250,624 -> 12,255,032 bytes (+0.04%).

### Peak memory

`FERROSCRIPT_TIMINGS=1`, warm caches, peak RSS of the `run` phase (MiB) and
the collector's peak post-collection occupancy (KiB), identical over two
runs:

| Workload | `7884bcd2` | Round 1 head `52be5e3a` | `5efd17bb` | `f5a03836` |
| --- | ---: | ---: | ---: | ---: |
| app-objects | 27 / 3,639 | 27 / 4,783 | 30 / 4,783 | 30 / 4,783 |
| app-vdom | 26 / 3,633 | 26 / 3,773 | 30 / 3,773 | 30 / 3,773 |
| app-templating | 28 / 4,033 | | 31 / 3,996 | 31 / 3,996 |
| app-text | 30 / 5,518 | | 29 / 2,714 | 29 / 2,714 |
| app-functional | 29 / 4,305 | 31 / 6,298 | 35 / 6,298 | 35 / 6,196 |
| app-json | 67 / 41,178 | | 69-70 / 41,979 | 69-70 / 41,979 |
| app-mapset | 30 / 5,801 | | 33 / 5,748 | 33 / 5,748 |
| app-classes | 22-23 / 2,264 | 23 / 2,225 | 26 / 2,225 | 26 / 2,225 |

Round 2 changes neither number. Round 1's commits leave peak RSS within
1 MiB through change 6; change 7 (string + int32) raises app-functional's
by 2 MiB and the peak post-collection occupancy of app-objects (+1.2 MB) and
app-functional (+2.0 MB), while the last post-collection occupancy falls
(app-objects 853 -> 807 KB, app-functional 3,275 -> 3,225 KB) with fewer
collections (full 31 -> 30 and 41 -> 17, minor 184 -> 142 and 302 -> 243):
fewer temporary strings move the collections, so the peak sample falls
at a fuller moment; nothing is retained longer. The +3 to +4 MiB from
`52be5e3a` to `5efd17bb` appear in every workload, including ones round 1
did not change (app-classes), and come with main's merge, not this lane.

### Tried and not kept

- **One piece buffer for the JSON serializer.** Writing every piece of the
  text into one array joined at the end, instead of a template per member
  and a join per container, made app-json 18% slower: each piece costs an
  `__es` call (`define_array_data_property`), more than the copies it
  saved. The lever is a native serializer for replacer functions and
  `toJSON`, as V8 has.
- **Comparing String keys directly in Map/Set lookups** (length and
  `fs_string_equals` instead of `strict_equal`): `map.set/get` with 64 keys
  2,198 -> 1,964, but `new Set(['a', ...])` (literal keys) +518 and
  `set.has` of a fresh string +126.

### Left for later

- JSON: native `stringify` with a replacer function and with `toJSON`, and
  native `parse` with a reviver (the largest gap in the survey: app-json
  is 2.7x V8 and behind QuickJS).
- Closure variable reads in app-mapset (`get_variable`, 14%) are scope
  lookups, a compiler matter.
- `new Set(array)` (11,371 against 1,550) and Set spread (4,098 against
  369): the per-add hashing, linear scans of small tables through
  `strict_equal`, and table growth from 3 entries.
- Spread still allocates its iterator and looks up `Symbol.iterator` and
  `next` (2,090 against 709); call spread copies through a builder array.
- for-in copying into `{}` (9,272): each new key resolves its name, checks
  the prototype chain through `fs_set_named_after_own_miss` and
  transitions.
- Out of scope here: inline zeroing of small fresh arrays (Wasmtime), the
  RegExp engine, named reads on mixed shapes.

## Round 3: JSON (from `d3702b1a`)

The design is in docs/json.md ("The general algorithm in the runtime");
this section has the cost analysis and measurements. Baselines are
`d3702b1a`.

### Where the time went

Per call on app-json's 1 MB document (950 records, about 45,000 values),
instructions at `d3702b1a` against node --jitless and QuickJS:

| Call | Share of app-json | Ferroscript | V8 jitless | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| `JSON.stringify(parsed, replacer)` | 38.6% | 692 M | 112 M | 358 M |
| `JSON.parse(slim, reviver)` | 32.7% | 587 M | 370 M | 375 M |
| `JSON.stringify(data)`, a `toJSON` per record | 14.9% | 266 M | 45 M | 261 M |
| `JSON.parse(plain)` | 6.4% | 114 M | 64 M | 163 M |

- **Replacer**, about 15,000 instructions per value, all in json.js's
  `encode`: a template literal per member and a join per container, so a
  member's text was copied again at every level (template concatenation
  10% and joins 6% of the call); `quote` through an `__es` call per key and
  string (6%); the replacer through `invoke` (`fs_scalar_invoke` and the
  explicit call path, 10%); the closure's own body and reads of its
  captured `stack`, `indent`, `gap`, `replacer` (`get_variable` 3%);
  `holder[key]` through the generic path (3%); `'' + i` for every element
  (3.5%); `typeof` chains and comparisons (6%). The replacer itself and
  the plain subtrees were a small part.
- **toJSON**: 37% of the call was already the native plain writer for the
  subtrees below each record; the rest was the same json.js machinery for
  the record level (joins 8%, templates 6.5%, quotes 4%, invokes 3%).
- **Reviver**: the parse with nodes was 15%; per node the walk made five
  `__es` calls (node value, children and source, the define helpers,
  8%), read `holder[key]` generically (5.6%), set up the closure's scope
  (`declare_variable` and `get_variable` 7%), defined `context.source`
  through `set_property_str`'s general path (2.8%), and called the reviver
  through `invoke` (4%).
- Round 2's single piece buffer showed the same thing from the other
  side: the prelude's cost is per `__es` call and per closure step, so the
  fix is to leave the prelude, not to restructure it.

### Changes

1. **`f6c5dbba`, a native general serializer, used for replacer
   functions.** `JSON.stringify(1 MB, replacer)` 692 M -> 214 M
   instructions per call (V8 112 M, QuickJS 358 M); 222 M at the final
   head. The commit message's 239 M was measured before the lazy
   recomputation of the prototypes' toJSON state, which is part of the
   commit (recomputing after every replacer call cost 6.8% of the call).
2. **`f4423867`, everything else on the general path uses it** (toJSON,
   accessors, proxies, wrappers, rawJSON, property lists), with plain
   subtrees written by `fs_json_write` into the same buffer; json.js's
   serializer is gone. `JSON.stringify(data)` with a toJSON per record
   266 M -> 145 M (V8 45 M, QuickJS 261 M); 146 M at the final head.
3. **`96df7ebb`, the reviver walk natively.**
   `JSON.parse(text, reviver)` 587 M -> 343 M (V8 370 M, QuickJS 375 M).
4. **`3af95bc4`, a fix:** the general serializer's rawJSON test referenced
   a type only the JSON natives declare; a runtime built without them
   (`backend::static_string_equality_tests`) failed to assemble. The test
   is now a stub the natives replace.

Plain `JSON.parse` (114 M, already ahead of QuickJS) was left: its profile
is flat across the scanner, number conversion and object construction. It
measures 103 M per call at the final head, without a change to the parser
(collections fall differently once the stringify steps allocate less).

### Workloads

Instructions and cycles (G), `d3702b1a` against `3af95bc4`; cycles are two
alternating runs on CPU 14 of a quiet host:

| Workload | Instructions | Change | Cycles | Change |
| --- | --- | ---: | --- | ---: |
| app-json | 35.849 -> 18.799 | -47.6% | 9.32 / 9.36 -> 4.46 / 4.45 | -52.3% |
| app-objects | 11.535 -> 11.467 | -0.6% | 2.70 / 2.71 -> 2.70 / 2.69 | 0% |
| app-vdom | 9.919 -> 9.961 | +0.4% | 2.46 / 2.45 -> 2.47 / 2.48 | +0.8% |
| app-templating | 10.846 -> 10.846 | 0% | 3.10 / 3.12 -> 3.09 / 3.09 | -0.6% |
| app-text | 9.885 -> 9.817 | -0.7% | 2.48 / 2.48 -> 2.49 / 2.49 | 0% |
| app-functional | 14.963 -> 14.948 | -0.1% | 3.85 / 3.83 -> 3.82 / 3.84 | 0% |
| app-mapset | 13.706 -> 13.714 | +0.1% | 3.34 / 3.26 -> 3.40 / 3.24 | 0% (noise) |
| app-classes | 11.924 -> 11.907 | -0.1% | 2.95 / 2.95 -> 2.95 / 3.00 | 0% (noise) |
| zoo-richards | 7.809 -> 7.810 | 0% | 1.96 / 1.94 -> 1.98 / 1.99 | +1.6% (noise) |
| tooling-acorn | 12.201 -> 12.055 | -1.2% | 3.75 / 3.64 -> 3.67 / 3.58 | -1.9% |

app-objects, app-text and tooling-acorn call JSON on values with accessors
or a final `JSON.stringify` that the general path now serves. app-vdom
uses JSON only for its result line, yet runs 41.6 M instructions (+0.4%)
more, identically on repeated runs, with the same collections; this was
not explained. A likely cause is the runtime's data layout: the shared
property slot cache indexes by name offset, and removing json.js's
serializer and walk changed the prelude's names, but that was not
verified.

Runtime size: the script runtime's Wasm 1,629,486 -> 1,626,237 bytes
(-3,249: json.js's serializer and walk are gone), its `.cwasm`
12,255,032 -> 12,259,216 bytes (+0.03%).

### Peak memory

Peak `VmRSS`, `RssAnon` and `RssFile` polled from `/proc/PID/status` every
2 ms, two runs each, binaries copied to fresh files just before (see the
note below):

| Workload | `d3702b1a` RssAnon / RssFile | `96df7ebb` RssAnon / RssFile |
| --- | ---: | ---: |
| app-json | 52,516 / 16,964 KiB | 53,196 / 16,752 KiB |
| app-objects | 10,712 / 17,644 KiB | 10,732 / 17,364 KiB |
| app-mapset | 14,316 / 16,756 KiB | 14,348 / 16,624 KiB |

app-json's anonymous peak is 0.7 MB higher: the general path writes the
whole result into one growing buffer (copied to exact size at the end)
where json.js held per-member strings.

**`RssFile` depends on the executable file's page-cache state, not on the
code.** The same `d3702b1a` binary measured 26.0-26.7 MiB of `RssFile` on
app-objects, app-mapset and app-text from a file that had been in place for
hours, and 17.4-18.8 MiB from a fresh copy of it (`cp`), with identical
`RssAnon`. File-backed peak RSS comparisons between binaries need fresh
copies (or the same file), or they measure the page cache instead.

### What did not help

- **Copying runs between escapes in `fs_json_put_string`** (instead of
  unit-by-unit writes after the first escape): app-json +1.8%, from the
  extra call per string. Reverted.

### What remains of the JSON gap

app-json is now 18.80 G instructions against node --jitless's 13.11 G
(1.43x, from 2.73x) and QuickJS's 27.81 G; cycles 4.46 G against 3.83 G
(1.16x). By call: the replacer stringify is 2.0x V8 (222 M against 112 M:
one guest call per value with its argument array and save/restore, then
the plain writer's per-unit quoting); the toJSON stringify 3.2x V8 (146 M
against 45 M: the remaining call is mostly the plain writer itself,
string quoting 25% and number formatting 13%, plus the toJSON calls); the
reviver walk is below both engines (343 M against 370 M and 375 M); plain
parse 1.6x V8 (103 M against 64 M: one allocation per value, and the
checks on every GC array access in the scanner, docs/json.md "Remaining
costs").

### Checks

At `3af95bc4`: `FERROSCRIPT_JS_VARIANTS=default,unoptimized` js_regressions
1,360 passed, 0 failed; `--lib` 477 passed, 0 failed, 22 ignored;
`tier0_js_corpus` (threshold 2, both variants, encode check) 1,360 cases,
failures=0; `tier0_independent_js_corpus` (threshold inf) 1,360 cases, 0
regressions. `tier0_js_corpus` also ran at `f6c5dbba` (1,358 cases,
failures=0). The first `--lib` run at `96df7ebb` failed
`backend::static_string_equality_tests` (the rawJSON type, fixed in
`3af95bc4`). Test262 was not run.

## Round 4: short strings (from `232bef23`)

### Where the instructions go

Per operation, instructions per loop iteration minus the loop `t = i`
(`micro.py`; 300,000 iterations), at `232bef23` against node --jitless and
QuickJS. "Literal" operands are string literals stored in an array (the
StaticString representation, UTF-16 in linear memory); "heap" ones are the
same text as one-byte heap Strings.

| Operation | Literal | Heap | V8 jitless | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| `a + b` (5-unit operands) | 987 | 1,043 | 433 / 464 | 905 |
| `a + '-' + b` | 1,740 | 1,796 | 686 / 638 | 1,456 |
| `'k' + i` | 662 | | 511 | 965 |
| `` `${a}:${i}` `` | 1,684 | 1,707 | 876 / 859 | 2,256 |
| `s.slice(2, 9)` (14 units) | 658 | 618 | 486 / 495 | 1,053 |
| `s.toUpperCase()` | 1,107 | 936 | 779 / 785 | 1,258 |
| `s += 'ab'` / `s += x` | 529 | 572 | 210 / 218 | 749 / 738 |
| `str[i]` / `charAt` / `charCodeAt` | 191 | 247 / 214 | 104 / 285 / 224 | 547 / 851 / 576 |
| `s.indexOf('ef')` / `s.includes('gh')` | | 599 / 1,088 | 413 / 457 | 768 / 863 |
| `'ab,cd,ef'.split(',')` / `[a,b,c].join('-')` | | 2,353 / 1,994 | 2,304 / 1,342 | 4,136 / 2,461 |
| `a === b` (equal, different objects) / `a < b` | | 231 / 584 | 141 / 123 | 151 / 231 |
| `obj[str]`, 4 keys | 410 | 391 | 279 / 229 | 461 / 589 |
| `String(i)` / `(i * 0.5).toString()` | | 582 / 1,685 | 426 / 798 | 751 / 1,528 |

**Literals are not the cause.** With the same text, literal operands cost
no more than heap Strings in concatenation (987 against 1,043) and template
literals, and 40 more in `slice`; only case mapping is clearly dearer (171,
a temporary byte array per call, `fs_memory_bytes`). Narrowing a literal's
UTF-16 units from linear memory costs about 8 instructions per unit, while
copying a heap String's units costs about 21 per unit (two bounds checks and
two heap-range checks per `array.get`/`array.set`) or an `array.copy`
libcall of about 60-70.

**`a + b` of two heap Strings** (1,043), by sampled function: the two
element reads 180; `+`'s dispatch (`fs_pair_add_ee_split`, `add`,
`fs_concat_string_values`) 65; `fs_string_concat` itself about 290 (the
operands' type tests, three times over: lengths, kinds, owner and rope;
the inline allocation of the byte array, 45, and its zero fill through the
`memory.fill` libcall, 35, which the vendored Wasmtime change removes; the
String's allocation, 35; the padding and ownership decisions; spills);
`fs_string_write` for the two operands about 330 (per call a prologue
saving five registers, four type tests, and the copy); the loop about 100.
Nothing in it is one large item: it is type tests, allocation, the copy's
per-unit checks and calls, each a few dozen instructions.

**`a < b`** (584) went through IsLessThan's ToPrimitive steps before the
code-unit loop; **`s.includes()`** (1,088) through the scalar call frontend,
where `indexOf` (599) is a call-site intrinsic; **join** copied parts of
up to 16 units one unit at a time.

Share of each workload in string operations at `232bef23` (inclusive of
their runtime helpers, by call chain; the `+` row also counts numeric
additions that reach `add`):

| Operation | objects | templating | text | functional | vdom | acorn |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `+`, `+=` (and `add`) | 11.8% | 4.7% | 1.2% | 1.9% | 4.9% | 0.8% |
| template literals | 0 | 1.7% | 0 | 1.2% | 0 | 0 |
| number to string | 0 | 1.6% | 0 | 1.1% | 0.6% | 0.4% |
| `<`, `>` on strings | 0 | 0 | 0 | 0.6% | 0.1% | 0 |
| `===` on strings | 0 | 0.3% | 0.1% | 0.4% | 0.1% | 0.1% |
| string as property key | 6.8% | 2.1% | 2.7% | 2.7% | 2.8% | 0.3% |
| slice, substring, charAt, `[i]` | 0.6% | 1.1% | 5.6% | 1.9% | 1.0% | 5.1% |
| indexOf, includes, startsWith | 0 | 0 | 1.3% | 0 | 1.6% | 0 |
| split, join | 0.1% | 8.3% | 9.1% | 2.2% | 0.2% | 0 |
| case, trim, pad | 0.7% | 1.6% | 1.5% | 0 | 0 | 0 |

(app-text's split includes RegExp splits.)

### Changes

| Commit | Operation | Before | After | V8 jitless | QuickJS |
| --- | --- | ---: | ---: | ---: | ---: |
| `9b9e9f24` string `<`, `>`, `<=`, `>=` call `fs_text_compare` directly | heap `a < b` | 584 | 373 | 158 | 231 |
| | heap `a <= b` | 444 | 227 | 121 | 227 |
| | literal `a > b` | 648 | 426 | 407 | 631 |
| | sort 8 strings with a `<` comparator | 15,798 | 10,842 | 8,535 | 30,309 |
| `be2d40f8` join and template parts copied in bulk into one-byte results | `join('')`, 8 six-unit pieces | 3,987 | 3,246 | | |
| | `[a,b,c].join('-')` | 1,994 | 1,872 | 1,342 | 2,461 |
| | `` `${a}:${i}` `` (heap / literal) | 1,707 / 1,684 | 1,498 / 1,521 | 859 / 876 | 2,256 |
| `738b23d1` `includes` and `endsWith` as call-site intrinsics | `s.includes('gh')` | 1,088 | 623 | 524 | 863 |
| | `s.endsWith('gh')` | 821 | 364 | 331 | 618 |
| | an Array's `includes` (failed callee test) | 1,076 | 1,132 | | |
| `5559328d`, reverted by `a1067e03` | see "Tried and not kept" | | | | |

The final head's `a + b`, `+=`, `'k' + i`, `slice`, `toUpperCase`,
`charAt`, `split`, `===`, keys and number formatting are unchanged.

### Workloads

Instructions (G), `232bef23` against `a1067e03` (the code of the final
head `fd954b28`), native:

| Workload | Before | After | Change |
| --- | ---: | ---: | ---: |
| app-objects | 11.467 | 11.467 | 0.0% |
| app-templating | 10.846 | 10.724 | -1.1% |
| app-text | 9.817 | 9.784 | -0.3% |
| app-functional | 14.948 | 14.863 | -0.6% |
| app-vdom | 9.961 | 9.952 | -0.1% |
| app-json | 18.799 | 18.814 | +0.1% |
| app-mapset | 13.714 | 13.692 | -0.2% |
| app-classes | 11.907 | 11.783 | -1.0% |
| zoo-richards | 7.810 | 7.810 | 0.0% |
| tooling-acorn | 12.055 | 12.055 | 0.0% |

Interpreter only (`FERROSCRIPT_TIER_THRESHOLD=inf run --tiered`):
app-objects 28.206 -> 28.206 G, tooling-acorn 33.758 -> 33.758 G.

Cycles were not measured: during the final runs the host's load average
was 28-30 (other agents' test suites), and alternating runs of the same
binary differed by up to 40%.

Runtime size: the script runtime's Wasm 1,626,322 -> 1,627,473 bytes
(+1,151), its `.cwasm` 12,263,528 -> 12,252,384 bytes (-11,144).

Memory (fresh copies of both binaries, peak polled from `/proc/PID/status`
every 2 ms, two runs): app-objects RssAnon 10,744 / 10,724 -> 10,724 /
10,736 KiB, app-templating 11,496 / 11,496 -> 11,488 / 11,488 KiB; the
tiered page (`time -f %M`) 52,988 / 52,816 -> 53,184 / 53,380 KiB.

### Tried and not kept

- **Classifying concatenation operands once** (`5559328d`): one type test
  per operand, one-byte operands copied in place, literals narrowed
  without `fs_string_write`'s dispatch. Heap `a + b` 1,043 -> 899 and
  `a + '-' + b` 1,796 -> 1,635, but literal operands and appends got dearer
  (`a + b` of literals 987 -> 1,059, `s += 'ab'` 529 -> 616; copying literal
  appends straight from memory made it 630), and the app workloads moved
  only -0.1% to -0.2%. Reverted in `a1067e03`, keeping its copy helpers for
  join and templates.
- **A cache of one-byte Strings for literals** (256 entries by data offset,
  materialized at a literal's second use, valid because unit data is never
  freed): literal `toUpperCase` 1,107 -> 994, but literal `slice` 658 ->
  735 and `split` 2,403 -> 2,443; app-objects -0.1%, app-templating
  -0.03%, app-text +0.08%. Not kept: it does not pay for its memory and
  invalidation rule.
- **Bulk copies in string + number** (`fs_concat_number`): app-objects
  +0.3% (its texts are one to six units, below `array.copy`'s break-even).
- Earlier rounds: a narrow concat fast path, and a single piece buffer for
  JSON.

### What remains of the string gap, and why

Short string operations stay 1.5-3x node --jitless: `a + b` 987 against
433, `'k' + i` 662 against 511, `slice` 658 against 486. The cost is
spread over pieces each of a few dozen instructions that come from how
Wasm GC code is compiled rather than from the runtime's algorithms:

- every `array.get`/`array.set` on a GC array has a bounds check and a
  heap-range check (about 21 instructions per copied unit), and
  `array.copy` is a libcall of 60-70;
- every new array is zero-filled through the `memory.fill` libcall (the
  vendored Wasmtime change being landed separately removes 26-56 per
  string operation);
- a string is two allocations (the String and its byte array), about 80
  instructions with initialization;
- each `ref.test`/`ref.cast` of an `anyref` is several instructions, and a
  String operation needs several (operand kinds, data kinds, output kind);
- runtime helpers are not inlined into large callers, so each helper call
  saves and restores registers.

A representation that kept short strings' units inside the String object,
or Wasmtime eliding the checks of loops over a fixed range, would address
these; neither is a contained runtime change.

## Round 5: iteration, Map and Set (from `c5799739`)

### Where the time went

Call-graph profiles at `c5799739` (native, `perf record -e instructions:u`,
samples attributed to the runtime entry the program called), against the
workloads' instructions under node --jitless (V8) and QuickJS-ng:

| Workload | Ferroscript | V8 jitless | QuickJS | Top operations (share of Ferroscript's instructions) |
| --- | ---: | ---: | ---: | --- |
| app-objects | 10.548 G | 5.693 | 13.555 | computed-key store `dict['k' + n]` 7.8%, `+` 3.8%, inherited reads in `describeEvent` 3.7%, `delete` 2.3% |
| app-vdom | 9.594 | 6.571 | 20.910 | GC 7.0%, `in` 2.8%, `Object.assign` 2.1%, `push` 1.9%, for-in 1.8% |
| app-templating | 10.544 | 6.010 | 16.352 | `String.prototype.replace` with a RegExp 30% (20.2% in the replace loop, 9.8% in the engine), `join` 2.3% |
| app-text | 9.455 | 7.134 | 18.896 | the RegExp engine 38%, `replace` 4.8%, `exec` 7.9%, `split` 2.9% |
| app-functional | 15.082 | 9.989 | 28.468 | array and call spread 10.5% (8.7% of it the iterator protocol's lookups), `replace` 2.2%, `sort` 3.7% |
| app-json | 18.655 | 13.056 | 27.814 | `JSON.stringify` 31%, `JSON.parse` 21.5%, reviver walk 15.1% |
| app-mapset | 10.521 | 5.539 | 26.328 | `Map.prototype.set` 10.8%, `get` 8.2%, `has`/`delete`/`Set` 7%, method reads on Maps 4% |
| app-classes | 10.767 | 7.995 | 14.224 | numeric index reads 3.4%, private fields 3.3%, `sort` 2.1%, `instanceof` 1.6% |
| tooling-acorn | 10.532 | 8.998 | 19.439 | GC 5.3%, `RegExp.prototype.test` 4.0%, property adds 2.9% |
| tooling-babel-parser | 9.290 | 8.217 | 18.790 | for-in key lists 5.4%, property adds 4.8%, `Math.imul` 2.3% |

Per operation (instructions per operation, an empty loop subtracted),
the largest gaps were in iteration and collections: `[...a, x]` 2,096
against V8's 531, `f(...args)` 2,256 against 378, `new Set(array8)`
10,883 against 1,672, `[...set8]` 5,043 against 437, `map.set` 1,276
against 407, `map.has` 792 against 260. A profile of `[...a, x]` put 44%
of it in GetIterator's `@@iterator` lookup and the `next` lookup (a walk of
the Array and Array.prototype, then of %ArrayIteratorPrototype%), and one of
`var [p, q] = a` 14% more in IteratorClose's lookup of `return`. A
`map.set` spent about 250 of its 840 instructions in the call itself
(scalar frontend, adapter, `new.target` check, receiver test) before the
hash and lookup.

### Changes

| Commit | Operation | Before | After | V8 jitless | QuickJS |
| --- | --- | ---: | ---: | ---: | ---: |
| `f6376bdf` array iteration protector | `[...a, x]`, 8 numbers | 2,111 | 1,029 | 679 | 6,809 |
| | `f(...args)`, 3 | 2,271 | 1,189 | 265 | 5,063 |
| | `g(...args, ...more)` | 3,583 | 1,421 | 1,981 | 6,740 |
| | `for (x of arr4)` | 2,728 | 2,186 | 2,761 | 3,873 |
| | `var [p, q] = arr2` | 2,447 | 1,446 | 1,349 | 2,724 |
| `4af5db38` collection lookup: identity first, strings compared directly | `map.get(str)`, 64 keys | 1,108 | 1,036 | | |
| | `counts.set(k, (counts.get(k) \|\| 0) + 1)` | 2,590 | 2,324 | | |
| `37022dd0` Map and Set call-site intrinsics | `map.set(i & 1023, i)` | 1,281 | 1,116 | 612 | 21,514 |
| | `map.get(i & 1023)` | 671 | 526 | 244 | 20,973 |
| | `map.get(str)`, 64 keys (with `4af5db38`) | 1,108 | 901 | 263 | 770 |
| | `counts.set(k, (counts.get(k) \|\| 0) + 1)` (with `4af5db38`) | 2,591 | 2,032 | 747 | 2,116 |
| | `map.has(i & 1023)` | 805 | 523 | 147 | 20,977 |
| | `set.has(i & 63)` | 811 | 529 | 186 | 1,837 |
| | `set.add(i & 63)` | 746 | 587 | 106 | 1,911 |
| | LRU `get`, `delete`, `set` | 3,088 | 2,557 | 757 | 4,574 |
| | a user `o.get(k)` (direct call kept) | 122 | 122 | 246 | 374 |
| | a user class's `c.set(k, v)` called from sloppy code | 389 | 423 | 303 | 657 |
| `44e493ab` collection spread in one resize, tables sized for an Array | `[...set8]` | 5,056 | 3,339 | 549 | 7,488 |
| | `new Set(array8)` | 10,894 | 8,575 | 1,585 | 12,303 |
| | `new Set(array100)` | 108,034 | 72,762 | 29,749 | |
| | `[...map4.entries()]` | 4,408 | 3,593 | 3,066 | |

(V8's numbers vary by about 30% between runs at these sizes; its empty
loop costs 150-200 instructions.)

- **Array iteration protector** (`fs_array_iteration_intact`). The
  realm's %Array.prototype%[@@iterator] and %ArrayIteratorPrototype%.next
  records are pinned on first use (the iterator prototype becomes an
  entries map so its `next` record is the one writes change) and checked
  by identity and index, as the Promise and RegExp protectors do: a write,
  a redefinition or a deletion of either is seen, and turns the protector
  off for good. While it holds, GetIterator of an Array with no own
  non-index properties whose prototype is the realm's Array.prototype
  creates the iterator without the lookup, the `next` lookup of such an
  iterator returns the pinned value, and array and call spread copy a
  hole-safe Array's elements without an iterator object. IteratorClose's
  `return` lookup for such an iterator is answered by the watch epoch
  (`fs_array_iterator_lacks_return`): every map on the chain from
  %ArrayIteratorPrototype% is watched, so adding or deleting a key on one
  of them, or changing a prototype, starts a new epoch, and the next close
  walks the chain again. State: one pins record per realm and one
  checked-prototype reference and epoch; nothing grows.
- **Collection lookup**: `fs_collection_find` compares a candidate by
  identity before classifying it (SameValueZero holds for identical
  values, NaN included), compares two Strings with `fs_string_equals`
  instead of `strict_equal`'s dispatch, and finds the bucket count with a
  shift.
- **Map and Set call-site intrinsics** (`get`/1, `set`/2, `has`/1, `add`/1,
  `delete`/1; docs/builtin-calls.md's mechanism): the helper runs the
  lookup or update when the callee's code is the Map or Set built-in and
  the receiver's internal slot is that kind of table, and otherwise makes
  the call the site made before. Because programs define methods with these
  names, `call_protocol` treats an intrinsic site like a scalar call: when
  the callee is the program's own unambiguous method, the site keeps its
  direct call (its operands are padded to a scalar call's), with the helper
  as the guard's fallback. A site whose callee is a user method that cannot
  be called directly pays the helper's test, about 35 instructions.
- **Collection spread and fill**: a spread of an intrinsic Map or Set
  iterator grows the target once to the table's live entries (no code runs
  between its steps, so they bound what remains) and trims it to what the
  cursor yields, instead of one length change and several reallocations
  for a handful of values; the constructors' Array fill sizes an empty
  table for the Array's length (the capacity growth reaches for distinct
  keys anyway; with duplicates at most twice what stays live).

### Workloads

Instructions (G), `c5799739` against `44e493ab`, native:

| Workload | Before | After | Change | V8 jitless | QuickJS |
| --- | ---: | ---: | ---: | ---: | ---: |
| app-objects | 10.548 | 10.548 | 0.0% | 5.693 | 13.555 |
| app-vdom | 9.594 | 9.593 | 0.0% | 6.571 | 20.910 |
| app-templating | 10.544 | 10.544 | 0.0% | 6.010 | 16.352 |
| app-text | 9.455 | 9.456 | 0.0% | 7.134 | 18.896 |
| app-functional | 15.082 | 13.278 | -12.0% | 9.989 | 28.468 |
| app-json | 18.655 | 18.656 | 0.0% | 13.056 | 27.814 |
| app-mapset | 10.521 | 9.457 | -10.1% | 5.539 | 26.328 |
| app-classes | 10.767 | 10.734 | -0.3% | 7.995 | 14.224 |
| tooling-acorn | 10.532 | 10.528 | 0.0% | 8.998 | 19.439 |
| tooling-babel-parser | 9.290 | 9.287 | 0.0% | 8.217 | 18.790 |

Interpreter only (`FERROSCRIPT_TIER_THRESHOLD=inf run --tiered`):
app-objects 21.953 -> 21.953 G, app-mapset 24.858 -> 24.564 G (-1.2%),
tooling-acorn 31.754 -> 31.754 G. The interpreter does not use call-site
intrinsics; it gains from the iteration and spread paths.

Collections (`FERROSCRIPT_TIMINGS=1`): app-mapset 16 full and 69 minor
collections -> 13 and 51; app-functional 23 and 270 -> 14 and 201 (no
iterator objects for spreads and destructuring of Arrays).

Cycles were not measured: the host's load average was 19-25 throughout.

Runtime size: the script runtime's `.cwasm` 12,218,936 -> 12,242,224 bytes
(+23,288, +0.19%); a whole-module `print(1)` 1,003,319 -> 1,006,636 Wasm
bytes (+3,317, +0.3%). `scripts/perf-gate.py` against `c5799739` passes:
Zoo instructions -0.04% to +0.01%, outputs +0.2-0.3%, compile and run peak
RSS within 1%. (A first gate run failed compile peak RSS by 5-6% on every
program, `print(1)` included: its candidate was a fresh copy of
`target/release/ferroscript`, whose mapped file pages read 4-6 MB more
RssFile than a byte-identical copy of an older copy did. Compare copies
made the same way.)

Memory (fresh copies of both binaries, peak polled from `/proc/PID/status`
every 2 ms, two runs): app-objects RssAnon 10,724 / 10,720 -> 10,732 /
10,736 KiB, app-functional 15,336 / 15,352 -> 15,332 / 15,360 KiB,
app-mapset 11,872 / 11,888 -> 13,028 / 13,028 KiB. The app-mapset growth
appears with the Map intrinsics (`37022dd0`: 12,908 KiB), which allocate
nothing: the GC heap's capacity grew from 8.3 to 9.2 MB with the faster
mutator (fewer collections, so the growth policy kept more headroom) while
the peak occupancy after a collection stayed at 5.0-5.1 MB. `44e493ab`
adds 0.1 MB of capacity; its peak post-collection occupancy read 5.4 MB in
one run, which may be collection timing or pre-sized tables and was not
separated.

### What did not help

- **Rejecting name-index candidates by their last unit**
  (`fs_find_static_string`, `fs_find_unit_string`): a computed key read
  `o['k' + n]` 2,842 -> 2,039 and `('k' + n) in o` 3,178 -> 2,375, but
  app-objects +0.17% and app-text +0.08%, and the eager variant made the
  dictionary store dearer (+145). The micro gain says misses probe long
  same-length chains in the runtime's name index; the index's hash or
  probe distribution is the thing to look at, not the comparison.

### What remains

- The RegExp engine (regress compiled to Wasm): 38% of app-text and 10%
  of app-templating plus their replace loops, about 2x V8's interpreter
  per match (`replace(/[&<>"']/g, fn)` 8,562 against 4,209). This is the
  engine's own code, outside the runtime.
- Map and Set operations still cost 2-4x V8: the method read on a Map
  (an object with an internal slot takes `fs_read_named_property_miss`,
  about 50 instructions) and the hash and probe (`fs_collection_find` is
  generic over key kinds). The Set constructor's own overhead (`bind`, the
  `add` lookup, the fill's checks) is 8,575 against 1,585.
- JSON (stringify, parse, the reviver walk): 68% of app-json, as after
  round 3.
- Computed-key stores and the name index (above); for-in key lists in
  babel-parser (5.4%).

### Checks

On `81ca4a6f` (the code of `44e493ab`): js_regressions in the default
and unoptimized variants (1,388 passed), the library tests (477 passed,
22 ignored), both tier 0 corpus suites, and `scripts/agents.py check`. The tier 0
corpus suites passed after each commit that touched iteration or
collections (`f6376bdf`, `37022dd0`, `44e493ab`).

## Round 6: the tooling survey's gaps (from `b531db91`)

Source: docs/operation-survey-tooling.md (measured at `c5799739`). The
per-operation rows were re-measured at `b531db91` with the survey's
micro-loops (`target/survey/ops.py` of the op-survey worktree: body minus
its own baseline body, N minus 0, one cache directory per binary); the
workloads with one cache directory per workload and binary. Everything
below is user-space instructions (`perf stat -e instructions:u`), native
unless stated, `b531db91` against `1e225191` (the code of this round's
last code commit). Main's later commits (`77ad11da`) are not merged here.

### Re-ranked at b531db91

| Operation | Ferroscript | V8 jitless | QuickJS | Where (survey shares) |
| --- | ---: | ---: | ---: | --- |
| `keys[i & 3] in o` | 1,664 | 170-188 | 355 | source-map 11% |
| `/^[a-z]+$/.test('abc')` | 3,580 | 1,157 | 3,646 | regexp, marked, source-map; 680 of it the ten-cell protector check |
| `o.nope` (4-deep chain / literal) | 312 / 309 | 65-85 / 52-68 | 245 / 117 | prettier 11%, four more |
| `o instanceof A` (depth 4 / miss) | 552 / 591 | 281-284 / 304-315 | 657 / 671 | uglify 16%, terser 12% |
| `a.push(i); a.pop()` | 920 | 495 | 1,323 | prettier, terser, postcss, uglify about 5% each |
| `Array.isArray(x)` | 450 | 199-204 | 390 | same |
| `String.fromCharCode(n)` | 627 | 206-211 | 680 | pdfjs 11% (string building) |
| `t === 'Identifier'` (t computed) | 385 | 130-146 | 173 | pdfjs 7%, postcss, prettier 4% |
| `m.get(k)` / `s.has(k)` (64 string keys) | 863 / 778 | 238-266 / 250-256 | 613 / 593 | terser 6.5%, prettier 2.4% |
| `a + b`, `s += 'a'` | 754, 460 | 191-205, 152-158 | 514, 621 | pdfjs, postcss |
| `f.apply(null, args)`, `fwd.apply(this, arguments)` | 935, 1,216 | 461-477, 911 | 1,186, 3,418 | raytrace 12%, prettier 4% |
| `new V2(i, 2, 3)` (three fields) | 1,126 | 710 | 3,092 | raytrace 12% |
| `objs[i & 7].type` (8 shapes) | 299 | 77 | 82 | not sized |
| `new Set(array8)` | 8,575 | 1,585 | 12,303 | mapset, functional |

### Changes

| Commit | Operation | Before | After | V8 jitless | QuickJS |
| --- | --- | ---: | ---: | ---: | ---: |
| `d6578ceb` `in` with a string key on plain Objects | `keys[i & 3] in o` | 1,664 | 426 | 170 | 355 |
| | source-map's `getArg` | 3,536 | 2,298 | 1,116 | 3,818 |
| `6010ad5f` + `9c666cdd` RegExp test checks only the pinned exec cell | `re.test('abc')` | 3,580 | 2,272 | 1,157 | 3,646 |
| | sticky `test` with lastIndex | 4,436 | 3,128 | 1,309 | 4,170 |
| `9fafa7cc` missing named reads from the site's chain record | `o.nope`, 4-deep chain | 312 | 175 | 85 | 245 |
| | `o.nope` on a literal | 309 | 172 | 52 | 117 |
| `e1d88e2a` instanceof reads a compact constructor's prototype | depth 4 hit | 552 | 289 | 281 | 657 |
| | miss | 591 | 315 | 304 | 671 |
| `00192f6e` Array method reads in fs_read_method_nonobject | `a.push(i); s = a.pop()` | 920 | 758 | 495 | 1,323 |
| `ad579d60` `Array.isArray` intrinsic | `Array.isArray(vals[i & 3])` | 450 | 315 | 199 | 390 |
| `8930ff70` `String.fromCharCode` intrinsic | `String.fromCharCode(65 + (i & 15))` | 627 | 358 | 206 | 680 |
| `2fbc4b36` + `1e225191` slot-object method reads | `m.get(k)`, 64 string keys | 863 | 790 | 266 | 613 |
| | `s.has(k)` | 778 | 705 | 256 | 593 |
| `a96a10ea` string against literal, two units per step | `t === 'Identifier'` | 385 | 343 | 146 | 173 |
| `d121145b` Set from an Array's storage | `new Set(array8)` | 8,575 | 7,478 | 1,585 | 12,303 |
| | `new Set(array100)` | 72,761 | 60,561 | | |

- **`in`**: a String or StaticString key on a chain of plain Objects takes
  its canonical name offset once (as hasOwnProperty's fast path does) and
  asks each map; a string that is no name is absent unless a map on the
  chain interns keys. A Proxy, an exotic object, an Array or interned keys
  take the general path.
- **RegExp test**: RegExpExec reads only `exec`, so a RegExp whose only own
  property is lastIndex now checks one pinned cell instead of the ten that
  the flag-reading methods need. The cheaper flag described in the brief (a
  flag cleared by writes to watched maps) was not built: there are 89 places
  in the runtime that write a property's value in place, and a sound hook
  needs all of them. `9c666cdd` fixes `6010ad5f`'s first form, which made
  the ten-cell check ten calls (octane-regexp +2.0% until fixed).
- **Missing reads**: a fragment in `fs_read_other_shape_at` answers
  undefined when the site recorded that the receiver shape's whole chain
  lacks the name (mode 512 + levels) and the watch epoch and first
  prototype still hold, without the general miss and
  `fs_read_inherited_at`.
- **instanceof**: the fast path needed the constructor's properties as an
  entries map; an ordinary function's are compact.
- **Array method reads**: the site's -2 mark (not `length`, not an index)
  lets `fs_read_method_nonobject` read Array.prototype's live entry at the
  hint for an Array without own named properties, as it already did for
  strings.
- **Intrinsics**: `isArray`/1 (an Array is true; a Proxy, Array.prototype
  and Functions take the built-in; anything else is false) and
  `fromCharCode`/1 (an integral Number within i32: `n & 65535`).
- **Slot-object method reads**: Maps, Sets, Dates and Errors with compact
  maps take the method read's inline paths (they are ordinary for named
  properties, `fs_plain_object_value`); entries-map ones (RegExps) miss
  at once, as before.
- **Strings**: `fs_string_equals_memory` reads a flat string's data without
  a call and compares one-byte text two units per 32-bit load.
- **Set fill**: the Array fill uses the iteration protector's pinned `next`
  and, for a Set from an Array whose elements read without guest code,
  puts the stored values directly.

### Workloads

| Workload | b531db91 | 1e225191 | Change | V8 jitless | QuickJS |
| --- | ---: | ---: | ---: | ---: | ---: |
| tooling-prettier | 14.631 | 13.898 | -5.0% | 9.02 | 21.52 |
| tooling-terser | 8.899 | 8.612 | -3.2% | 7.05 | 15.69 |
| tooling-uglify | 5.278 | 5.185 | -1.8% | 3.93 | 8.67 |
| tooling-source-map | 11.897 | 10.661 | -10.4% | 8.87 | 21.39 |
| tooling-postcss | 10.186 | 9.856 | -3.2% | 7.72 | 17.32 |
| octane-pdfjs | 15.735 | 14.764 | -6.2% | 11.12 | 30.68 |
| octane-regexp | 15.109 | 15.111 | +0.02% | 3.27 | 26.93 |
| tooling-marked | 1.328 | 1.281 | -3.5% | 0.90 | 53.87 |
| zoo-raytrace | 8.201 | 8.222 | +0.25% | 6.27 | 16.61 |
| app-objects | 10.548 | 10.371 | -1.7% | 5.69 | 13.56 |
| app-vdom | 9.593 | 9.303 | -3.0% | 6.57 | 20.91 |
| app-templating | 10.544 | 10.343 | -1.9% | 6.01 | 16.35 |
| app-text | 9.456 | 9.378 | -0.8% | 7.13 | 18.90 |
| app-functional | 13.278 | 13.054 | -1.7% | 9.99 | 28.47 |
| app-json | 18.656 | 18.591 | -0.3% | 13.06 | 27.81 |
| app-mapset | 9.457 | 9.004 | -4.8% | 5.54 | 26.33 |
| app-classes | 10.735 | 10.586 | -1.4% | 7.99 | 14.22 |

(V8 jitless and QuickJS: the survey's table at `c5799739` for the first
nine, round 5's measurement for the app workloads.)

zoo-raytrace's +0.25% comes from `9fafa7cc` (+10 M) and `00192f6e`
(+8 M), with the same 0 full and 361 minor collections before and after:
the new fragments run on its inherited-read and Array paths before the
records it uses.

Interpreter only (`FERROSCRIPT_TIER_THRESHOLD=inf run --tiered`):
app-objects 20.800 -> 20.718 G, app-mapset 23.241 -> 23.178 G,
tooling-source-map 32.324 -> 31.152 G (-3.6%).

Collections: app-mapset 13 full and 51 minor -> 14 and 55 (heap capacity
9.31 -> 8.52 MB, peak post-collection occupancy 5.41 -> 4.91 MB);
app-functional 14 and 201 -> 14 and 200.

Sizes: the script runtime's `.cwasm` 12,246,832 -> 12,256,200 bytes
(+0.08%); a whole-module `print(1)` 1,006,636 -> 1,008,546 Wasm bytes
(+0.19%).

Peak RssAnon (fresh copies of both binaries, polled every 2 ms, two runs):
tooling-source-map 20,492 / 20,508 -> 20,492 / 20,500 KiB; app-mapset
13,004 / 13,000 -> 12,244 / 12,236 KiB; tooling-prettier 25,360 / 25,328
-> 22,016 / 22,012 KiB. The decreases follow the GC heap's capacity (the
growth policy reacting to collection timing; prettier's capacity was 17.9
MB at `b531db91`), not retained data.

### What did not help

- **Reading `apply`'s array argument from storage** in
  `fs_apply_dispatch`: no change (935 both); the scalar-argument pass
  replaces that path for small lists. Discarded.
- **A better hash for the name index**: a simulation of the index (3,000
  random names and `k0`..`k996`, two slots per name) gives 1.5-2.6 probes
  with FNV-1a and 1.5-2.4 with a finalizer, so the probe chains are not
  long in general; round 5's fresh-key gain remains unexplained.

### What remains

- String building (`a + b` 754 / 191, `s += 'a'` 460 / 152): unchanged;
  round 4's analysis (per-unit array checks, two allocations) stands.
- `f.apply` (935 / 461), constructor property adds (1,126 / 710),
  megamorphic reads (299 / 77): not attempted.
- RegExp: the flag-reading methods still check ten cells per call
  (octane-regexp about 4.6%); the subject copy (about 11% of
  octane-regexp) is inherent to an engine in linear memory and already
  cached across four subjects; the engine itself.
- instanceof in uglify (15% of it) already took the fast path: the
  constructors there are entries maps; its cost is the chain walk.
- `===` on computed strings stays 343 against 146.
- for-in key lists (babel-parser 5.4%).

## Round 8: what round 6 left (from `907178f0`)

Everything below: user-space instructions, native unless stated,
`907178f0` against `31ceb42b` (the round's last code commit), one cache
directory per workload and binary, per-operation rows with the survey's
micro-loops (body minus its own baseline body, N minus 0). RegExp code is
another lane's this round and was not touched.

### Re-ranked at 907178f0

| Operation | Ferroscript | V8 jitless | QuickJS | Where |
| --- | ---: | ---: | ---: | --- |
| `s += String.fromCharCode(c)` | 858 | 322 | 1,284 | pdfjs, postcss (string building) |
| `s += 'abcd'` / `s += 'a'` | 519 / 460 | 155 / 151 | 979 / 621 | same |
| `a + b`, two literals / two heap strings | 754 / 810 | 191 / 199 | 514 / 514 | same |
| `parts.push('ab')` then `join` per 64 | 675 | 457 | 933 | |
| `f.apply(null, args)` / `fwd.apply(this, arguments)` | 939 / 1,220 | 457 / 910 | 1,186 / 3,418 | raytrace 12%, prettier 4% |
| rest parameters `r(i, 2, 3)` | 607 | 502 | 1,369 | |
| `new V2(i, 2, 3)` (three fields) | 1,126 | 648 | 3,092 | raytrace 12% |
| `objs[i & 7].type` (8 shapes) | 301 | 84 | 82 | terser about 4%, prettier 1.6%, pdfjs 0.2% (self time of the polymorphic read helpers) |
| computed `t === 'Identifier'` | 343 | 145 | 173 | |

### Changes

| Commit | Operation | Before | After | V8 jitless | QuickJS |
| --- | --- | ---: | ---: | ---: | ---: |
| `5075f56c` read paths reordered | zoo-raytrace | 8.234 G | 8.213 G | | |
| | `o.nope` through a 4-deep chain | 175 | 182 | 85 | 245 |
| | `a.push(i); a.pop()` | 758 | 758 | 495 | 1,323 |
| `31ceb42b` short appends into an owner | `s += 'a'` | 460 | 362 | 151 | 621 |
| | `s += 'a'`, strings up to 64 Ki units | 456 | 355 | 272 | 901 |
| | `s += 'abcd'` | 519 | 442 | 155 | 979 |
| | `s += String.fromCharCode(c)` | 858 | 707 | 322 | 1,284 |
| | `a + b`, two literals | 754 | 762 | 191 | 514 |
| | `a + b`, owner `a` and a 5-unit `b` | 810 | 893 | 199 | 514 |

- **Read paths (`5075f56c`)**: round 6's missing-name fragment ran before
  the holder cache in `fs_read_other_shape_at`, and the Array block before
  the Function test in `fs_read_method_nonobject`. The holder cache now runs
  first, and Function receivers are tested right after the Array mark. Six
  orders were measured (raytrace 8.197-8.235 G, terser 8.606-8.704 G,
  prettier 13.845-14.036 G); this one is the only one that leaves every
  measured workload at or below `907178f0`: zoo-raytrace -0.26%,
  tooling-prettier -0.25%, octane-pdfjs -0.21%, terser, source-map and
  postcss within +0.03%. A missing read pays 7 instructions more (the
  holder cache's failing test). The remaining cost in front of Function
  reads is the Array mark test (three instructions).
- **Appends (`31ceb42b`)**: a string that owns spare one-byte capacity and
  appends a literal or flat one-byte piece of 1 to 4 units writes it in
  place in `fs_string_append_short` and passes ownership on, without
  `fs_string_concat`'s length dispatch, kind scans, capacity helper and
  copy helper. A loop of single-character appends was already amortized
  linear (owners grow by 50%, 25% from 64 Ki units, and pass their spare
  capacity to the next result; ropes are built only for non-append shapes
  and flatten on first read), so each step allocates one String and no
  array. The cost: an owner followed by a piece that does not qualify
  (longer than four units) pays the helper's failing tests, +83 for an
  owner `a` and a 5-unit `b`; app-functional +0.11% with unchanged
  collection counts.

### Workloads

| Workload | 907178f0 | 31ceb42b | Change |
| --- | ---: | ---: | ---: |
| tooling-prettier | 13.880 | 13.842 | -0.28% |
| tooling-terser | 8.605 | 8.599 | -0.07% |
| tooling-uglify | 5.063 | 5.054 | -0.17% |
| tooling-source-map | 10.657 | 10.628 | -0.27% |
| tooling-postcss | 9.803 | 9.813 | +0.10% |
| octane-pdfjs | 14.765 | 14.250 | -3.48% |
| tooling-marked | 1.269 | 1.269 | +0.03% |
| zoo-raytrace | 8.234 | 8.213 | -0.26% |
| zoo-richards | 7.831 | 7.831 | 0.00% |
| zoo-deltablue | 10.158 | 10.150 | -0.08% |
| app-objects | 10.369 | 10.367 | -0.02% |
| app-vdom | 9.302 | 9.286 | -0.17% |
| app-templating | 10.216 | 10.229 | +0.12% |
| app-text | 8.390 | 8.372 | -0.21% |
| app-functional | 13.052 | 13.067 | +0.11% |
| app-json | 18.591 | 18.568 | -0.12% |
| app-mapset | 9.004 | 9.004 | 0.00% |
| app-classes | 10.586 | 10.594 | +0.07% |

Interpreter only: octane-pdfjs 36.866 -> 36.383 G (-1.3%), zoo-raytrace
29.284 -> 29.284 G, app-text 15.611 -> 15.592 G. Collections: app-mapset
14 full and 55 minor, app-functional 14 and 200, before and after. Sizes:
script runtime `.cwasm` 12,256,432 -> 12,260,792 bytes (+0.04%); a
whole-module `print(1)` 1,008,546 -> 1,009,150 Wasm bytes (+0.06%). Peak
RssAnon (fresh copies of both binaries, two runs): octane-pdfjs 23,480 /
23,472 -> 23,468 / 23,468 KiB, app-text 9,288 / 9,284 -> 9,288 / 9,296
KiB, tooling-prettier 22,016 / 22,004 -> 22,072 / 22,084 KiB.

### A short-string representation: sized proposal

Today a flat heap string is two GC objects: a `String` struct (`data`,
`info`, `length`, plus `length_box` and `hash` in the shipping build: a
28-byte object, 32 with alignment) and its `StringBytes` or `StringChars`
array (12-byte header plus the units, rounded to 8). A 10-unit one-byte
string is 32 + 24 = 56 bytes in two allocations. Keeping a short string's
units inside the object (one array type whose first eight bytes hold the
info, ASCII and hash words) would make it one allocation of 12 + 8 + 10 =
30 -> 32 bytes.

What each operation allocates today, and what it would save:

| Operation | Allocations now | With inline units | Saved per operation |
| --- | --- | --- | --- |
| `a + b` (short result) | String + array | one object | one allocation, about 40 instructions of the ~80 two allocations cost (round 4), and ~24 bytes |
| number to string, template, `join` of short results | String + array | one object | same |
| `s.slice` / `substring` | one String viewing the source array | one object and a copy of the units | none: views would have to stay a separate form, or copy (worse for long sources) |
| `s += ch` on an owner | one String (the array has spare capacity) | an owner needs spare capacity, so a separate form | none |
| `charAt`, `str[i]`, `fromCharCode` (< 256) | none (shared pool) | none | none |

So the gain is about 40 of `a + b`'s 754-893 instructions (5%), and
about 24 bytes per live short concatenation result. The cost: a third
representation that every reader of string units must test (one more
type test, a few instructions, in each of the runtime's string paths, of
which there are several hundred), views and owners kept as they are, and
the shipping config's `String` field additions (src/string_lengths.rs),
JSON, RegExp subject transfer, the interner and constant pools moved to
the new layout. Literals (`StaticString` in unit data) would not change,
so the eval census's view of literal data would not either. This round's
measurements say the contained costs are elsewhere: `a + b`'s profile is
`fs_string_write` (33%, of which the `array.copy` libcall above four
units is about 9%), `fs_string_concat`'s own dispatch (22%) and the
operator's frontend (`add`, `fs_concat_string_values`, 13%); the second
allocation is a minority. Not recommended now.

### What did not help

- **Reading `apply`'s array elements in place** in
  `fs_apply_get_index` (the scalar-argument pass's apply dispatch calls
  it per element): `f.apply(null, [1, 2, 3])` 928 -> 913. Not kept;
  `fwd.apply(this, arguments)` goes through `fs_forward_apply` and the
  explicit-protocol call (`fs_call_scalar_explicit` 19%, `fs_call_explicit`
  14%, `get_arguments_element` 14%).
- **Checking the piece first** in `fs_string_append_short`, or gating its
  call on the piece's length: the appends lost 14-40 instructions of their
  gain, and the owner-plus-long-piece case gained 10-50; octane-pdfjs
  -2.8% instead of -3.5%.

### What remains

- `a + b` 762 / 191 and the owner-plus-long-piece case (893); `array.copy`
  for pieces of more than four units goes through a libcall.
- `f.apply`: arguments are read one call per element
  (`fs_apply_get_index`) and the forwarding form runs the full call
  protocol.
- Constructor field adds: `fs_set_property_add_at` is 41% of `new V2(i, 2,
  3)`, about 155 instructions per field, with one values array (four
  slots) per object; the per-field site checks (shape, mode, extensibility,
  watch epoch, prototype identity, transition probe) dominate, not
  allocation. Reaching the final shape in one step needs the compiler to
  recognise a constructor's leading `this.x = ...` run and check the site
  once; not attempted.
- Megamorphic reads: terser about 4%, prettier 1.6% (self time of the
  polymorphic read helpers); a per-site polymorphic cache needs a larger
  site cell. Not attempted.
- for-in key lists (babel-parser), `===` on computed strings (343 / 145),
  instanceof chain walks (uglify), Map/Set and the Set constructor: as in
  round 6.

## Round 9: the built-in sweep, Date local time (from `5779d5a9`)

The sweep (bench/sweep/builtins.py, docs/builtin-sweep.md) measured 551
operations: geometric mean Ferroscript / node --jitless 2.62, 127 rows over
5x. This round fixed `Array.from` (`8ef37dad`), typed-array
`indexOf`/`lastIndexOf`/`includes` (`ec0e9e6a`) and Date: local time is now
the host's zone (`ee380251`, `2b6a7632`; docs/date-local-time.md) and the
getters are built-ins (`29ec4ee3`). Per-row numbers are in
docs/builtin-sweep.md, "Round 9 fixes". The remaining worst rows (typed-array
and default sort, long-string `indexOf`, URI coding, two-byte case mapping,
`toSpliced`, `flat`, `map.size`, Date formatting and parsing) are round 10.

## Round 10: sorting (from `12b8047a`)

- `Array.prototype.sort` without a comparator stays native for every item
  kind. Numbers, booleans, null and BigInts are converted once and sorted by
  their strings (their ToString runs no code). Objects and Symbols are
  compared through a built-in comparator, which calls ToString on both
  operands at every comparison as SortCompare does. Only non-arrays and
  arrays that are not plain or dense still take the prelude algorithm.
- `toSorted` copies, then sorts with the intrinsic `sort`, which is captured
  before guest code runs.
- A typed array's default `sort` and `toSorted` map each element's bits to an
  i64 key whose signed order is the numeric order (-0 before +0, NaN last;
  BigUint64 flips the top bit), sort the keys and store them back. No values
  are boxed. Shared and detached buffers keep the general path.
- `Object.prototype.toString` returns a literal `[object Tag]` when there is
  no string `@@toStringTag`. Two literals compare in linear memory.

What remains: the 64-element typed sort is about 30k instructions against
V8's 2–3k. Most of that is the merge over i64 GC arrays plus a per-element
generic load and store. An eight-object default sort (42k) is dominated by
`ToString` of a plain object (ToPrimitive's `@@toPrimitive` miss, the
`toString` lookup and call).

## Round 11: array copies

- `with`, `toSpliced` and `flat` are native for Arrays. They are wrapped with
  `JAWSM.ArrayNativeMethod` where each one is actually installed:
  `with` in src/ecmascript/array_copying.js, `flat` in src/iterables.js.
  These definitions replace the ones in vendor/jawsm/prepend.js.
  - `with` and `toSpliced` copy an Array whose indices are its dense cells,
    when its storage is plain. A hole reads as undefined. The result keeps
    unboxed numbers when the source has them, has no holes, and every new
    value is a Number.
  - `flat` takes an absent or Number depth and the default species. It runs
    FlattenIntoArray natively, with the full lookup for array-likes and
    proxies reached by IsArray.
- `Array.from` and spread of a Set or Map iterator over keys or values read
  the table's live entries in place after the first cursor step. The empty
  `Array.from` result starts with cell storage, so its numbers are not boxed
  first.

What remains on these rows is fixed cost per call. The arguments vector
(`fs_scalar_fallback`) is built because native builtins have no scalar body.
`fs_array_species_is_default` looks up `constructor` and `@@species` on
every call. For a Set source, `Array.from` also has to look up `@@iterator`
and `next` and create the iterator object.

## Round 12: strings

- `encodeURI`, `encodeURIComponent`, `decodeURI` and `decodeURIComponent`
  run in Wasm (`fs_uri_encode`, `fs_uri_decode`). Each counts its output,
  then writes it into storage of the exact size. Input with nothing to
  change is returned as is. src/ecmascript/uri.js now only converts the
  argument.
- `toUpperCase` and `toLowerCase` of strings outside the one-byte fast path
  use the Unicode 17 tables from Wasm (`fs_string_case_general`), including
  Final_Sigma and multi-unit expansions. The table lookups are generated in
  src/ecmascript/strings.rs. The runtime declares stubs of them, and
  `raw()` now replaces a stub's body instead of adding a second function.
- ToNumber of a String tries `fs_string_number_fast` first. It accepts an
  optional sign, at most 15 significant digits with an optional point, and
  an optional exponent of up to three digits, with a power-of-ten scale
  within ±22. That integer times or divided by an exact power of ten is
  correctly rounded. Anything else takes StringToNumber.
- A template whose first part is a String of at least 64 units, longer than
  the rest, appends the rest with `fs_string_concat`. It appends into the
  owner's spare capacity, so an accumulation copies O(n) units in all
  instead of the whole text every time.
- `fs_text_scan` (used by indexOf, includes and split) loops over absolute
  indices.

### Long-string indexOf

A 10,000-unit scan costs 17 instructions per unit (191k before this round,
171k after). V8 jitless takes 922 instructions, because it uses a
vectorized memchr. The loop is one `array.get_u` per unit, and Wasmtime
lowers each of those to:

- the loop bound: `cmp`, `jg`;
- the array bounds check, which reloads the length from the object
  (`cmp 0xc(%rdi)`, `jae`);
- a GC-heap check that the 64-bit address of the element fits the 32-bit
  heap (`lea`, `shr $32`, `test`, `jne`);
- the load itself: `lea`, `movzbl`, `cmp`, `je`;
- the increment and moves.

Wasm GC has no wider load from an i8 array and no bulk search, so the DSL
cannot do better than one element per access. Closing the gap needs
Wasmtime or Cranelift work:

1. Drop the GC-heap address check once the array bounds check has passed.
   An in-bounds element lies inside its object, which lies inside the heap.
   This is about 4 instructions per access on every GC array access, not
   only here.
2. Hoist the length load out of loops over an unchanged array.
3. Add a builtin libcall that runs memchr (or a SIMD search) over an i8 or
   i16 GC array range, for `fs_text_scan` and `fs_string_contains_at`.

(1) and (2) would bring this row to about 9 instructions per unit. Only (3)
gets near V8.

## Round 13: per-call overhead of native built-ins

### What the scalar fallback costs

src/call_arguments.rs gives a function a scalar body only when every use of
its argument vector is a recognised read: the count, `first_argument_or_null`,
`second_argument_or_null`, `get_arguments_element(arguments, k)` or
`arguments[k]` for k < 4. Any other use makes the function ineligible.
Passing the vector to a helper is enough. Each call to an ineligible
function goes through `fs_scalar_fallback`, which:

1. dispatches on the count;
2. allocates a JSArgs array of 1–4 elements (no allocation for zero);
3. makes an indirect call into the vector body.

Making `Array.prototype.slice` eligible saved 108 instructions per call
(1,614 to 1,506), and `TypedArray.prototype.indexOf` saved 324. The rest of
the 1.1–1.5k fixed cost of a call such as `a.slice()` breaks down as:

- the scalar dispatch `fs_call_scalar0`, about 100 instructions;
- the method lookup, `fs_read_method_nonobject` and `fs_read_method_at`;
- before this round, the species check, about 400 instructions.

To count rows, a build with a counter in `fs_scalar_fallback` (never
committed) ran each row 200 times and subtracted the base loop. 121 of the
549 measurable rows made at least one fallback call per iteration. After
this round, 56 do. 306 runtime functions were ineligible before and 224
are now.

### What changed

- The helpers behind the following natives take the argument count and the
  first three values instead of the vector: the Array callback methods, the
  reduce methods, `Array.from`, the DataView getters and setters, the
  TypedArray search and callback methods, the typed-array constructors
  (including shared views), `Map`/`Set` `has`/`delete`/`forEach`,
  `WeakMap`/`WeakSet` `delete`, String
  `includes`/`startsWith`/`endsWith`/`padStart`/`padEnd`, the Error
  constructors, `Object.defineProperty`/`Reflect.defineProperty` and
  `Iterator.prototype.take`/`drop`. Their natives read only recognised
  forms, so they are eligible.
- Natives that fall back to the prelude (`pop`, `shift`, `slice`, `sort`,
  `reverse`, `fill`, `flat`, `flatMap`, `with`, and the callback and reduce
  methods) rebuild the vector only on that slow path
  (`fs_array_generic_args`). Each has at most three parameters. Arguments
  past the third become undefined, which their prelude algorithms never
  read, and the count is kept.
- The species check (`fs_array_species_is_default`) has a protector,
  `fs_array_species_intact`. On first use it pins two cells:
  %Array.prototype%'s "constructor" entry (record and index in its
  dictionary map) and %Array%'s @@species entry (record, index and
  accessor cell). Each later check compares those cells and their values
  with the intrinsics. A write, redefinition, deletion, map
  re-materialisation or a realm with a different Array.prototype fails the
  comparison. The protector then turns off for good, and every check takes
  the full lookups again (`fs_array_species_lookup`), so restoring the
  intrinsics still works.
- A native that is now eligible but is called through the vector ABI
  (`Function.prototype.call`, `apply`, spread calls) goes through its
  adapter, which reads the vector into scalars. `set.difference`, whose
  prelude calls `has` and `delete` through `call1`, is 3% slower.

### What needs compiler-side changes

The remaining 56 rows are blocked by three things, none of which can be
fixed inside the runtime DSL:

1. **Variadic natives.** `push`, `unshift`, `splice`, `concat`,
   `toSpliced`, `Array.of`, the Array constructor, `Object.assign`,
   `Math.max`/`min`/`hypot`, `String.prototype.concat`,
   `String.fromCharCode`/`fromCodePoint`, `console.log` and `bind`. A
   scalar body sees only four values, so these must stay ineligible. The
   fix in src/call_arguments.rs: let a function be eligible with a guard
   (count > 4 calls an unchanged copy of the vector body), keeping both
   bodies for such functions.
2. **JavaScript functions that use `arguments`.** The Date constructor and
   setters, `toLocale*`, the Intl and Temporal prelude, and user code (the
   `call.arguments-*` and `rest-params` rows) are in this group. Their
   compiled body materialises an arguments object. Eligibility needs the
   frontend to lower `arguments.length` and `arguments[k]` (k < 4) of a
   non-escaping `arguments` to the recognised reads.
3. **Protocol entries.** The generator resume path keeps the vector for
   the resumed frame (`resume_arguments`). The others are Promise
   combinators and reactions, bound-function, proxy and `new Function`
   calls. Each needs its own scalar entry in the call protocol.

The ~100-instruction `fs_call_scalar0` dispatch (callee type checks, the
code-table load and an indirect call) is also compiler-generated.

## Round 14: small frequent built-ins and Date

- Getters: `fs_call_getter` reads the intrinsic Map/Set `size` and
  `Symbol.prototype.description` getters without calling them, when the
  receiver is of their own kind. The typed-array `length` getter already
  worked this way.
- A Symbol's named reads look up Symbol.prototype's own properties directly
  instead of the generic walk.
- DataView and typed-array method reads use the per-site holder record that
  primitives use (`fs_view_holder`):
  - a DataView's holder is its direct prototype;
  - a typed array's holder is %TypedArray%.prototype, valid while its kind
    prototype's map provably lacks the name;
  - neither applies to receivers with own named properties;
  - a site whose name is a CanonicalNumericIndexString is never recorded.
- `fs_binary_to_index` takes an integral Number in range directly.
- BigInt64/BigUint64 `indexOf`/`lastIndexOf`/`includes` compare stored
  words with the search's 64 bits when the BigInt fits the kind.
- BigInt division by a one-limb divisor (below 2^24) uses short division.
  Before, every BigInt division went bit by bit.
- The Set methods step a Set's own values iterator in place when its `next`
  is the intrinsic (`__es.is_set_iterator`). The spec's Gets of `keys` and
  `next` still happen.
- Date:
  - Date.UTC and the Date constructor's field form convert and compute in
    Wasm (`fs_date_from_values`). They keep the specification's
    floating-point expressions, and `%` is computed exactly by `fs_f64_rem`.
  - The string forms (toISOString, toUTCString, toString, toDateString,
    toTimeString) format in Wasm (`fs_date_format`).
  - Date.parse of the date-time string format parses in Wasm
    (`fs_date_parse`). The legacy toString and toUTCString forms still take
    the prelude.
  - Implementation-defined inputs (four-digit fractions, a space separator,
    out-of-range years) behave as before. They differ from V8.
  - Not done: the setters, which still use the prelude's
    `makeDateFromParts`, and toLocaleDateString, which goes through Intl.

## Round 15: heavy built-ins with no JIT benefit

- Typed-array default sort and toSorted sort on the kind's own storage
  (`fs_typedarray_sort_direct`). No element is boxed or converted.
  - 8-bit kinds: a counting sort.
  - 16- and 32-bit kinds: keys whose unsigned order is the numeric order (a
    signed value's sign bit flipped; a Float32's bits mapped so that -0
    precedes +0 and NaN, canonicalized, comes last). Up to 512 elements
    they are merged as i32 (`fs_i32_merge_sort`); beyond that, an LSD radix
    sort with 256 buckets per byte. The radix sort's fixed bucket passes cost
    more than a merge for short arrays.
  - Float64 and BigInt64/BigUint64 words: i64 keys read straight from the
    word storage and merged.
  - Float16 views and linear-memory storage keep the previous path.
- `String.prototype.split` with a one-unit separator in one-byte text makes
  one pass of the bulk unit search (`fs_units_index_of_u8`, host memchr from
  16 units), recording where each piece ends, then builds the pieces. A
  literal input converts to a String once: `convert_static_string_to_string`
  now caches conversions of literals of up to 256 units, 256 entries direct
  mapped by address. Two-byte literals keep the earlier path.
- 8-bit typed-array `indexOf`/`includes` use the same bulk search. Byte
  storage (`[mut i8]`) is the same type as `StringBytes`.
- `toSorted` is native (`Array_toSorted`, kind 25): it copies a copyable
  Array, with holes read as undefined, then sorts the copy through
  Array_sort's native path.
- JSON.stringify caches each shape's keys in their quoted JSON form, one
  byte array per key, for 64 shapes by id (`fs_json_key_chunks`). It
  appends them with one array copy instead of converting the name and
  escaping it unit by unit.

## Round 17: picks from the 3d24e3c6 sweep

- The Date time setters (setHours, setMinutes, setSeconds, setMilliseconds
  and their UTC forms) are built-ins (`fs_date_set_time`).
  - They read the time value, then convert each given argument in order,
    then return NaN for an invalid date. Otherwise they compute MakeTime from
    the given fields and the current ones, then MakeDate, UTC (for the local
    forms) and TimeClip, and store the result.
  - The prelude versions used `arguments.length`, which builds an arguments
    object, and JS field arithmetic.
- JSON.stringify:
  - It writes int32 numbers with i32 digit arithmetic straight into the
    output.
  - It keeps the intrinsic prototypes' toJSON check across calls while the
    watch epoch is unchanged. Object.prototype, Array.prototype and
    Function.prototype are watched, so adding or deleting a key on one of
    them, or changing a prototype, recomputes it.
- `fs_date_local_offset` no longer queries the zone for times far outside
  the time value range: the host's zone lookup panicked on such times, which
  field arithmetic produces (`setHours(1e20)`), and TimeClip rejects the
  result anyway.
- Tried and not kept:
  - An own-data hit in `fs_read_named_property_miss` for non-plain receivers
    (Error objects): Error.message-read went from 332 to 197, but map.size
    and Error.stack-read rose by about 50 each, and map.size is the more
    common read.
  - Shared boxes for small string lengths: a cache probe costs more than
    allocating a Number.
  - A getter shortcut in the miss path's dictionary-holder branch: map.size
    became slower.

## Round 18: typed arrays

Measured with the sweep's per-operation instructions (`bench/sweep/builtins.py`,
rows `typed.*`), main `b460c1a4` against the branch at `d59f0fdd`. Every
digest is unchanged. Over the 86 measured rows, the typed-array group's
geomean against node --jitless went from 2.92x to 1.71x.

| Rows | main | branch | jitless |
| --- | ---: | ---: | ---: |
| Int16/Uint16 indexOf (1024 elements) | 30,000 | 1,461–1,471 | 5,782–6,003 |
| 4- and 8-byte indexOf | 19,805–23,778 | 10,037–10,737 | 4,459–6,567 |
| Float64Array.from(array of 8) | 12,201 | 2,484 | 1,620 |
| Int16/Uint16 fill (64 elements) | 6,178 | 1,996 | 546–683 |
| subarray | 4,147–4,174 | 1,560–1,611 | 558–756 |
| slice | 4,643–4,765 | 2,253–2,682 | 715–3,357 |
| set from a typed array (32 elements) | 1,539–1,631 | 660–702 | 93–574 |
| DataView setFloat64 | 962 | 563 | 73 |
| DataView getInt32 | 839 | 621 | 329 |
| new-16 | 1,543–1,610 | 1,059–1,114 | 491–3,261 |
| other fill rows | 1,452–2,202 | 1,187–1,752 | 578–814 |

What each change does:

- Method reads on typed arrays were never cached.
  - DataViewRecord and Uint8ArrayRecord are identical structs, so Wasm GC
    gives them one type, and `ref.test` cannot tell them apart.
  - As a result, the holder fill marked every typed-array site as a DataView
    site (mark -5). It then failed to find the name on the kind prototype and
    gave the site up (mark -1).
  - From then on, every `ta.method(...)` call took the complete lookup, which
    cost about 265 instructions per call.
  - Bit 8 of `length_tracking` now tells the two record kinds apart.
  - The miss path reads a view's method through the site's holder record in
    an out-of-line function. Keeping it out of line keeps map.size at its
    cost: when the code was inlined into the miss path, map.size went from
    321 to 352.
- `fill` of 2-, 4- or 8-byte elements over byte storage stores the first
  element, then doubles the filled run with `array.copy` (log2(n) host
  memmoves). Before, it made one generic store call per element.
- `set` from a typed array of the same kind has a direct case
  (`fs_typedarray_set_direct`).
  - It applies to fixed-length views over ordinary non-resizable attached
    buffers, an undefined or non-negative integral offset, and a source that
    fits.
  - It does one `fs_storage_copy`, which is a memmove within one buffer, as
    the specification's same-type copy requires.
  - Every other case takes the existing general path, unchanged.
- Species protector for typed arrays (`fs_typedarray_default_species`).
  - Conditions for SpeciesConstructor to be the intrinsic without running
    user code:
    - The receiver has no own properties.
    - Its prototype is the kind's intrinsic prototype, whose "constructor"
      is a data property holding the intrinsic constructor.
    - That constructor has no own symbol-keyed properties and inherits from
      %TypedArray%.
    - %TypedArray%'s @@species is the intrinsic getter.
  - The last condition is a pinned-cell protector, as for Array (round 13).
    A write, redefinition or deletion of %TypedArray%[@@species] turns it off
    for good. Every other condition is checked on each call.
  - When the conditions hold, slice allocates the result directly and
    subarray wraps the source buffer directly. They repeat the constructor's
    detach and range checks, because index coercion can detach or shrink the
    buffer.
- Construction:
  - When NewTarget is the intrinsic constructor itself, the constructor
    skips the `prototype` read: that property is non-writable and
    non-configurable.
  - The view and buffer objects are allocated with their records in one
    step.
  - `new T(array)` and `T.from(array)` without a mapper convert an Array of
    Numbers (holes and undefined become NaN) directly. This applies when the
    Array iterates plainly (the array iteration protector holds) and its
    storage is plain (a hole reads as undefined).
  - Any other element, or a BigInt kind, takes the iterator path.
- `copyWithin` over byte storage is one `array.copy` (a memmove) once both
  ranges are inside the live buffer. Before, it copied byte by byte.
- indexOf, lastIndexOf and includes:
  - Two-byte elements over byte storage use the bulk byte search (round 15)
    for the low byte, then check alignment and the high byte. After 8 false
    hits, the search falls back to the element loop.
  - Forward 4- and 8-byte scans are unrolled by four.
  - Float searches for a nonzero, non-NaN value compare bits. A value that
    float32 cannot represent never matches a Float32Array element.
- DataView:
  - setFloat64 cost 962 instructions (profile shares on main):
    - about 210 for the method read through the miss path;
    - about 160 for the scalar call frontend and the Number box of the
      argument;
    - about 310 for the native body and its conversions (ToIndex, ToNumber,
      the call check);
    - about 210 for the store: the buffer record, the view length, an
      `fs_buffer_bytes` lookup and one shift-and-branch iteration per byte.
  - The accessors now have a direct case (`fs_dataview_get_direct`,
    `fs_dataview_set_direct`). It applies when the receiver is a fixed-length
    DataView over an ordinary fixed-length attached buffer with byte storage,
    the index is an integral Number in range, and the value is a Number.
    Stores and loads are then unrolled for each byte order.
  - The DataView getters (arity 1 and 2) and setters (arity 2 and 3) are
    call-site intrinsics (src/intrinsics.rs). With unboxed variants, the
    index and value reach the direct store without a Number box.
  - The "set" intrinsic now also covers TypedArray.prototype.set. It checks
    its callee for each built-in, so Map.prototype.set still costs one
    comparison. With the shared check it had cost 7 more instructions per
    call.

Controls:

- Instructions, N minus 0, median of 3, main `b460c1a4` against `d59f0fdd`:

  | Workload | Change |
  | --- | ---: |
  | app-objects | 0.000% |
  | app-json | +0.000% |
  | app-functional | +0.001% |
  | tooling-prettier | +0.001% |
  | zoo-navier-stokes | +0.001% |
  | app-mapset | +0.018% |

- The 22 Map and Set sweep rows move by at most 0.19%.
- Whole-link output grows by about 13 KB (+0.5% for app-objects, +0.9% for
  app-json). This comes from the new runtime code and intrinsic helpers.
  Runtime-linked units are unchanged.

What is left:

- Float32Array set-from is still 7.5x jitless (700 against 93). Most of the
  remaining cost is the call: the method read, the intrinsic dispatch and
  `fs_typedarray_set_same_kind`'s type tests.
- DataView setFloat64 is 7.7x (563 against 73). About 170 instructions are
  still the method read through `fs_read_method_at` and the holder record,
  and about 150 are the direct store's checks and byte stores.
- 2-byte element access costs twice as much as 4-byte (write-read 694
  against 322): 2-byte kinds live in byte storage. An i16 storage array, as
  4- and 8-byte kinds have, would make element access one load. It would
  also let indexOf use the `[i16]` bulk search. It is a storage-format
  change across the element paths, so it was not made this round.
- 4- and 8-byte indexOf is 1.6–2.4x jitless at about 9.5 instructions per
  element (a bounds check per load). A host search for i32 and i64 arrays
  would need a Wasmtime builtin, as `fs_units_index_of_u8` has.
- sort-64 rows remain 3–5.7x (rounds 10 and 15).

## Round 19: collections, reflection and Proxy

Measured with the sweep's per-operation instructions. Main is `586f8f60`
(main with round 18). The branch is at the round's last code commit. Every
digest is unchanged.

| Row | main | branch | jitless |
| --- | ---: | ---: | ---: |
| object.values | 4,926 | 877 | 1,631 |
| set.union | 13,177 | 3,204 | 1,451 |
| set.intersection | 11,470 | 3,068 | 1,614 |
| set.difference | 12,179 | 3,410 | 1,811 |
| object.entries | 5,445 | 1,530 | 3,808 |
| proxy.new | 1,494 | 530 | 152 |
| object.getOwnPropertyNames | 2,209 | 807 | 275 |
| proxy.get-no-trap | 1,119 | 655 | 122 |
| proxy.get-trap | 2,253 | 1,321 | 443 |
| map.size | 321 | 258 | 23 |

### Records that share a Wasm type

Wasm GC canonicalizes structurally identical struct types, so `ref.test`
cannot tell such records apart. These pairs in vendor/jawsm/src/wasm.rs have
identical field layouts:

- DataViewRecord and Uint8ArrayRecord. Round 18 fixed the misfiled method
  sites; the code tells them apart by bit 8 of `length_tracking`.
- DisposableStackRecord and ErrorStack. This was a real bug:
  `Error.isError(new DisposableStack())` was true, and the DisposableStack
  methods accepted Error objects (`dispose.call(new Error)` returned instead
  of throwing). DisposableStackRecord now has a `brand` field.
- AsyncFromSyncIteratorRecord and WrapForValidIteratorRecord. Each is tested
  by `ref.test` on an Object's value. The async-from-sync record now has an
  i64 `brand`, because an i32 would have made it a StringRope.
- StaticString and BindingMetadata. BindingMetadata never reaches a
  JavaScript value position.
- RegexBuilder and Property. RegexBuilder is never type-tested.
- Pollable and GeneratorResume. Neither is type-tested.
- PropertyMap and Object. This pair is intended (docs/object-model.md).

ProxyRecord and AsyncDisposableStackRecord already carried brands. A script
that groups the struct definitions by field types lists the pairs (see the
round-19 report).

### Map and Set reads

- Map, Set and WeakMap records (CollectionTable) do not share a type with
  anything.
- Their method sites are cached: src/lookups.rs's `fs_read_method_at` treats
  slot objects like plain Objects. Its `fs_read_named_property_at` does not,
  so `map.size` took the runtime miss path. Map.prototype is a watched chain
  (depth 257), so the miss's depth-1 shortcut failed and the read went
  through `fs_read_inherited_at` and `fs_call_getter`.
- The miss path now reads a Map's or Set's inherited name through the site's
  record (`fs_read_collection_at`, out of line) and answers the size getters
  from the table. Result: 321 to 258.
- The rest of the cost is the read entry and the miss function's frame. A
  further gain needs src/lookups.rs to route CollectionTable receivers before
  the miss.
- src/lookups.rs replaces `fs_read_named_property_at`, `fs_read_method_at`
  and `offset_to_string` wholesale. The DSL bodies of these functions in
  wasm.rs are not what runs.

### Set methods

- union, intersection, difference, symmetricDifference, isSubsetOf,
  isSupersetOf and isDisjointFrom are natives (`fs_set_method_direct`).
  They are installed as `JAWSM.ArrayNativeMethod(100 + kind, general)`.
- The direct case applies when the receiver is a Set and the argument is a
  Set without own properties, whose prototype is the intrinsic Set.prototype.
  That prototype's size accessor, has and keys must be the intrinsics, and so
  must %SetIteratorPrototype%.next. These are checked on every call against
  the stored values, without allocating a descriptor.
- In that case GetSetRecord and the iteration run no user code, so the result
  is computed on the tables. The specification's size branches keep its
  result order.
- Every other case runs the prelude algorithm unchanged.
- The natives take their names from the prelude functions' unmaterialized
  names, so the runtime adds no name strings. Name strings are data offsets,
  and adding them moved object.for-in-inherited by +19% through
  src/lookups.rs's offset-keyed caches.

### Proxy

- **Construction.** `new Proxy(...)` read `Proxy.prototype` on every
  construction: Proxy has no such property, so the read walked to
  Function.prototype. That read was also observable: a getter defined on
  `Proxy.prototype` ran.
  - The new site now treats the Proxy constructor as one whose prototype
    never matters, since it discards the ordinary instance.
- **Named reads.** These no longer turn the name into a string and back
  (`fs_proxy_get_named`). A handler without a get trap is answered by its own
  shape and %Object.prototype%'s, without the walk.
- **Get-trap invariant check.** It reads a plain compact target's shape
  attributes instead of building a descriptor object.
- The fast handler read applies only to the get trap. For handlers that have
  their trap, the extra own-slot test made has, set, apply and construct
  traps 53 instructions slower.

### Objects

- For a plain Object whose compact shape holds only default-attribute data
  properties under non-index names, Object.values and Object.entries copy
  the shape's values directly. Getters and index keys take the general path.
- Object.getOwnPropertyNames uses the shape's shared name list when every
  property has default attributes.

### Controls

Instructions, N minus 0, median of 3, main `586f8f60` against the branch:

| Workload | Change |
| --- | ---: |
| app-objects | +0.90% |
| app-json | -0.17% |
| app-functional | -0.32% |
| tooling-prettier | +0.04% |
| app-mapset | -0.15% |
| app-proxy | -1.76% |

The app-objects change comes from garbage-collection phase, not from code
that runs:

- app-objects uses no Set or Proxy.
- With the branch, the run has one fewer minor collection and a peak live
  size after collection of 5.07 MB instead of 4.80 MB.
- Main plus 14 closures allocated at start-up, and no other change, gives
  +0.69% with the same collection counts and the same 5.07 MB peak.
- Main plus three unused names (the round-16 K=3 probe) gives -0.03%.

### Not done

- Map and Set construction (new-from-pairs 6,014 and new-from-array 6,089,
  against 1,029 and 1,539 jitless) goes through the prelude constructors.
  The table is already pre-sized, and the remaining cost is the JS
  constructor call and the linear find in small tables.
- Iteration and spread rows were not reached.
- proxy.set-trap and the other traps keep the descriptor-object invariant
  checks.

## Start-up: what the runtime does before the first statement

Attribution (round 1). Profiled with `perf record --call-graph fp` over 300
runs of an empty script and 60 runs of the warm page (`run --tiered`), on
main `586f8f60` with round 19.

**Empty script:** 25.0M instructions per run.
- `fs_runtime_start` is about 4.1M instructions and 1.76M cycles: about 17%
  of instructions and 17% of user cycles (20% of the guest thread's).
- Within that:
  - Prelude JavaScript run at start (`init`): 80%.
  - `install_globals`, which creates about 400 native functions eagerly:
    19%.
- The prelude's share by top-level function:

  | Source | Share |
  |---|---:|
  | prepend.js | 17% |
  | javascript.js | 16% |
  | temporal.js | 15% |
  | intl.js | 11% |
  | collections.js | 9% |
  | iterables.js | 7% |

- At the first statement the GC heap holds 472 KiB. There are 924 shapes and
  about 900 function objects.

**Warm page:** runtime start-up is 1.7% of the page's instructions.

**Sized and deferred:** lazy Temporal, lazy Intl and lazy intrinsic tables.
Together they are under 1% of the warm page, at most about 0.4 ms per store.
- Temporal and Intl are added to the script runtime by src/units.rs, which
  another agent owns.
- A runtime-only variant would wrap temporal.js in a function that the first
  `Temporal` access runs.

The page's larger items, in order:
1. RegExp compile at construction (9.6%, from 33 `RegExp("…")` calls). Done
   as start-up round 2; see docs/regexp-engine.md, "Lazy compilation of
   constructed RegExps".
2. Class method definition (about 8%).

## Start-up round 3: class method definition

Before this round, defining one method cost about 1,290 instructions native
and 2,770 in the interpreter. `fs_define_class_method` did the following for
each method:

- turned the key string into a name with a hash lookup;
- checked for a non-configurable existing property through
  `get_own_property_str`, which looked the name up again and allocated a
  property record from a compact map;
- set the function name;
- stored through `set_property_str`, which looked the name up a third time
  before the compact map searched for its slot again.

`fs_define_class_method_named`, which native code calls with an interned
name, first turned that name into a string (`offset_to_string`) and then did
all of the above.

Now:

- The key's name is looked up once (`fs_class_key_name`). The named variant
  uses the compiler's name directly.
- The redefinition check reads the target's map without making a record
  (`fs_plain_own_flags`).
- A method new to a compact map is appended with its shape transition and no
  second lookup (`fs_compact_define_new`, split out of `fs_compact_define`).
- Static methods (a Function target), Symbol keys and keys the program never
  names take the previous general path.

Instructions per class definition (one class expression with M methods,
20,000 per run):

| Methods | native | tiered (threshold 2) | interpreter (inf) |
|---:|---:|---:|---:|
| 1 | 5,584 → 5,020 | 6,934 → 6,523 | 6,929 → 6,518 |
| 5 | 10,750 → 7,348 | 18,087 → 15,447 | 18,082 → 15,443 |
| 20 | 30,145 → 16,022 | 59,713 → 48,719 | 59,709 → 48,714 |

The warm page went from 223.5M to 221.2M instructions (-1.0%).

On the page, `fs_define_class_method` remains 4.3% of samples. About a
fifth of that is the key's name lookup: the page's names are the unit's, so
it goes through `fs_find_unit_string`. The interpreter makes that lookup
because the tier-0 class lowering (src/tier0/direct_eval.rs `class_key`)
does three things for a non-computed identifier key:

- pushes a string constant;
- applies `Op::PropertyKey`, which turns a StaticString into a String
  through ToPrimitive and ToString;
- calls `fs_define_class_method`.

Emitting the interned name and calling `fs_define_class_method_named`, as
native code does, would remove the lookup, the conversion and the string
constant. That is the compiler agent's code. The rest is shape transitions
for new prototype maps and interpreter dispatch per method.

## Start-up round 4: tier-0 class keys

### What changed

- In src/tier0/direct_eval.rs, the class method loop now handles a
  non-computed identifier or string-literal key directly. It covers such keys
  when they are nonempty, have no lone surrogate, and do not start with a
  digit or '-' (so they are never canonical numeric strings).
- For those keys it passes the interned name (`Arg::Name`) to
  `fs_define_class_method_named` or `fs_define_class_accessor_named`, as
  native code does.
- Before, it pushed a string constant, applied `Op::PropertyKey` (a
  StaticString → String conversion through ToPrimitive and ToString), and
  called the string-keyed entry, which looked the name up again.
- The two calls are appended to the intrinsic table, so the indices of
  existing entries do not change.
- Computed keys, numeric-looking literals, private names and the constructor
  keep their previous paths.

### Measured

Instructions per class definition, against round 3 on the same main
(`3ea70533`):

| Methods | Tiered (threshold 2) | Interpreter |
|---:|---:|---:|
| 1 | 6,473 → 6,042 | 6,468 → 6,037 |
| 5 | 15,352 → 13,207 | 15,348 → 13,202 |
| 20 | 48,460 → 39,861 | 48,456 → 39,856 |

The warm page went from 174.8M to 171.8M instructions (-1.8%).

### Deferred-bodies cache

Bodies stored by the previous build are not reused: the build is part of the
`.tier0-bodies` stem. A shared cache directory held both builds' files after
a warm run of each, and both outputs matched node.

### What remains in fs_define_class_method_named

Of `fs_define_class_method_named`'s page samples:

- About a quarter is `offset_to_string`, which makes the method's `name`
  string from a unit name.
- About a third is shape work for the new prototype maps.

Passing each name's UTF-16 length from the emitter, so that the string came
from the literal cache without a search, left the page unchanged
(171.74M against 171.76M). It also made the 20-method interpreter row worse
(43.5k against 39.9k), because of the extra operand, so it was not kept.

## Start-up round 6: Intl construction

Measured with main `2650c7ce` plus rounds 2–4 as the base. The page makes
21 `Number.prototype.toLocaleString()` calls and 1 `supportedLocalesOf`
call, and constructs no NumberFormat directly. Each `toLocaleString`
constructed a full NumberFormat: about 250k instructions.

The Intl objects' internal slot arrays (`newSlots` and the Collator and
DateTimeFormat records) were filled with `append`. `append` is a
`defineProperty` call with a fresh descriptor object per slot, so that
Array.prototype setters cannot observe the internal list. That accounted for
about half of the construction cost.

Changes, all in src/intl.js:

- **Slot arrays as literals.** An array literal defines its elements
  directly, as `append` does, without a descriptor or a call per slot.
- **NumberFormat records for calls without options**, with no locales or
  one locale string (`toLocaleString()`, `new Intl.NumberFormat('en')`).
  - Such a call reads its options only from a fresh null-prototype object and
    canonicalizes a string, so none of its steps is observable.
  - The record is kept per string, and each instance gets a copy of it.
  - Only successful records are kept, so an invalid tag still throws every
    time.
  - The cache holds 32 entries and is cleared when full. It is per realm, as
    every prelude binding is.
- **ResolveLocale for NumberFormat, by requested locales and numbering
  system.** The same bound applies. Every option read still happens in its
  original order on every construction.

Instructions per operation (the format of an existing instance is the
control):

| Operation | Before | After |
|---|---:|---:|
| `toLocaleString()` | 249,990 | 45,991 |
| `new Intl.NumberFormat('en')` | 214,458 | 9,340 |
| four locales in turn | 215,641 | 9,578 |
| with an options object | — | 42,352 |
| `nf.format(x)` | 46,158 | 37,383 |
| `new Intl.PluralRules('en')` | 194,757 | 45,031 |
| `new Intl.DateTimeFormat('en')` | 265,590 | 163,079 |
| `new Intl.Collator('en')` | 132,683 | 76,971 |

PluralRules shares `newSlots`; DateTimeFormat and Collator had the same slot
loop.

The warm page went from 171.8M to 168.8M instructions (-1.8%). The empty
script is unchanged: 25.18M against 25.17M instructions.

Fault counts moved by up to 70 between two copies of the same build. That
depends on the page-cache state of each copy of the binary: freshly copied
binaries of both builds fault 1,050 and 1,049 times.

## Start-up round 7: class definitions

### What the page needed

The warm page defines 1,345 classes, each from its own site and each once.
A cache keyed by site does nothing for a site that runs once. In
instructions per class, distinct sites (one class per site, as on the page,
including first-execution emission) cost more than one site repeated:

| Methods | Distinct sites | One site repeated |
|---:|---:|---:|
| 1 | 5,976 | 6,037 |
| 5 | 18,429 | 13,202 |
| 20 | 65,948 | 39,857 |

### What changed

- **The class constructor's `prototype` becomes read-only inside its compact
  shape.** `fs_class_prototype_readonly` reconfigures the attribute in place.
  Before, `fs_class_prototype_readonly` looked the record up with
  `propertymap_get`, which turned the constructor's compact map into an
  entries map for every class. The static members were then defined into
  that entries map.
- **The redefinition check of a class method no longer builds a key index
  for every intermediate shape.** It used `fs_compact_slot`, which indexes a
  shape of more than four keys on a filter hit. Every method gives the
  prototype a new shape, so each shape got a table. Now the check uses the
  absence filter, then any index that already exists, then a scan of the
  keys (`fs_compact_slot_no_index`).

### Results

- **Warm page** (main `bf246208` with rounds 2–6): 164.9M → 151.4M
  instructions (-8.1%), and peak RssAnon 20.9 → 17.4 MiB. The prototype
  change is almost all of it: the variant without the scan gives 152.2M.
- **Controls:** app-classes +0.04%, tooling-acorn unchanged.
- **Class rows** (instructions per class, before → after):

  | Methods | Mode | Distinct sites | One site repeated |
  |---:|---|---:|---:|
  | 1 | native | 4,978 → 5,077 | 4,972 → 5,067 |
  | 1 | interpreter | 5,976 → 5,670 | 6,037 → 5,799 |
  | 5 | native | 14,535 → 14,521 | 7,346 → 7,317 |
  | 5 | interpreter | 18,429 → 18,009 | 13,202 → 12,851 |
  | 20 | native | 53,326 → 52,975 | 15,874 → 15,559 |
  | 20 | interpreter | 65,948 → 65,240 | 39,857 → 39,086 |

  The tiered rows match the interpreter rows to within 15 instructions.

### Tried and dropped

**Pre-sizing the prototype's values array** from the count of declared
methods (an intrinsic emitted after class set-up). It made no difference on
the page (151.43M against 151.41M), and the extra dispatch cost the
five-method row about 260 instructions.

**Deferring each method's `name` string** was not done:

- A unit name's interned id is an offset into the unit's data. Turning it
  back into text needs that unit's name table: `offset_to_string` searches
  the table of the unit current at the time of the call.
- A function from one unit can be reflected while another unit is current,
  so an id stored on the function would be read against the wrong table.
  `fs_named_builtin` keeps lazy ids for runtime names only, for this reason.
- A sound deferral would store the table as well as the offset. It would
  also have to keep that unit's data alive for as long as the function
  lives, which the dynamic-retention accounting does not model.
- The measured gain is small anyway. Passing the name's length from the
  emitter, so that the string needed no search, moved the page by under 0.1%
  and the 20-method distinct-site row by 0.7%.

### What remains

What remains per class is mostly interpreter dispatch per method and lazy
function creation, plus first-execution emission of each site, which belongs
to the host. A bulk "define these methods" intrinsic driven by a static
record per site would remove the per-method dispatch. Native code already
has such a batch (src/tier0/class_methods.rs). Doing it for tier 0 means a
new bytecode record format, which is outside this round.

## External buffers: element and DataView fast paths

Views over another module's memory (`ExternalBytes`, docs/typedarray-storage.md)
used to take the general element path: about 1,300 instructions per element
in the library probe, against about 840 for an ordinary Uint8Array.

### What changed

- **Element reads and writes.** `fs_typedarray_get_f64_fast` and
  `_set_f64_fast` now call `fs_typedarray_get_f64_other` / `_set_f64_other`
  where they called the general function. That function tests multi-byte
  views of byte storage first, then external storage: one `call_indirect`
  into the memory's accessor block, with the kind's conversion in line. The
  rest goes to the general function, as before.
- **Why out of line.** In line, or as a separate exit with its own call, the
  external case made the fast functions save two or three more registers on
  every call: an ordinary Uint8Array loop got 6 to 12 instructions slower per
  element. Calling the new function at the existing slow-path exit keeps the
  fast functions' machine code as it was.
- **DataView.** `fs_dataview_get_other` / `_set_other` handle linear storage
  (large buffers) and external storage with one load or store, plus a byte
  swap for big-endian accesses. They run after the byte-storage direct
  functions decline, called from the call-site intrinsics and the DataView
  built-ins. The direct functions are unchanged: making them test the extra
  storages cost ordinary DataView loops 3 to 13 instructions (one more
  saved register).
- The general integer DataView paths make one external call instead of one
  per byte.

### Measured

Instructions per element.

**Library probe** (a script unit; `i < v.length` in the loop):

| Row | Before | After |
|---|---|---|
| external, typed arrays, read and write | 1,261–1,316 | 913–957 |
| ordinary Uint8Array, read / write | 837 / 833 | 838 / 834 |
| ordinary Int16, Int32, Float32, Float64 | 1,062–1,096 | 906–957 |
| external DataView `getUint32`/`setUint32` | 3,343–3,548 | 2,551–2,607 |
| ordinary DataView | 2,275–2,378 | 2,276–2,380 |

**Native `run`, ordinary 64 KiB buffer, length hoisted:**

| Row | Before | After |
|---|---|---|
| Uint8Array read / write | 207 / 182 | 207 / 182 |
| Int16Array read / write | 397 / 407 | 279 / 251 |
| Int32Array read / write | 425 / 432 | 299 / 269 |
| Float32Array read / write | 416 / 416 | 298 / 261 |
| Float64Array read / write | 436 / 433 | 325 / 284 |
| DataView (four rows) | 578–692 | 578–695 |
| DataView over a 4 MiB buffer, `getUint32` LE | 1,166 | 762 |
| DataView over a 4 MiB buffer, `setUint32` BE | 1,141 | 706 |

**Interpreter, ordinary buffer** (tier threshold inf):

| Row | Before | After |
|---|---|---|
| Uint8Array read / write | 761 / 728 | unchanged |
| Int16Array read / write | 951 / 953 | 833 / 797 |
| Float64Array read / write | 990 / 979 | 879 / 830 |

**Workload:** app-typedarray 4,499.4M → 4,498.5M.

Multi-byte views of a small `new ArrayBuffer` (below the linear threshold,
256 KiB) used to go to the general path as well. They are the ordinary rows
that improve.

An external access stays 50–100 instructions above an ordinary one:

- the fast path's failed casts;
- the call to the out-of-line function and its checks;
- the accessor's width tests.

A per-site or per-view cache of the block's base would not remove any of
these. The base is one field read after the storage cast, which every access
needs anyway.

### The 640–840 instructions per element of an ordinary loop

This is not caused by top-level code. Native, the same loop measures:

| Loop | Per element |
|---|---|
| in a function (as the probe has it) | 639 |
| at top level | 875 |
| `v.length` hoisted | 207 |
| `v.length` in the condition, no element read | 462 |

Most of the cost is the `v.length` read in the loop condition. A typed
array's `length` read has no fast case: it reaches
`fs_read_named_property_miss` and the intrinsic getter, and its result is
compared boxed. The element read itself is about 18 instructions; the rest
is the generic element dispatch and the addition.

## Typed-array `length` reads

`for (i = 0; i < v.length; i++)` over a typed array cost about 430
instructions per iteration for the length alone:

- the length sites (`fs_length_read_at`, `_split_at`) had no typed-array
  case, so the read went to `fs_read_named_property_miss`;
- that path looked up %TypedArray%.prototype's `length` (a property-map
  lookup per read) and compared the getter with the intrinsic;
- the result was then compared boxed: `fs_pair_less_than_ne_value`, then
  `cast_ref_to_i32_bool`.

### What changed

- **The length sites** send an Object holding a Uint8ArrayRecord to
  `fs_length_typed_read` / `_split`, passing the same arguments as the
  final read call. Arrays and strings are tested first and keep their code
  and saved registers. A plain object's `length` pays two more tests.
- **`fs_typedarray_length_fast`** makes no calls. It answers for:
  - a fixed-length typed array, not a DataView, over an attached
    non-resizable ordinary buffer;
  - whose own map and ordinary direct prototype have no `length`, judged
    by their key filters;
  - whose prototype's prototype is the pinned compact %TypedArray%.prototype,
    with the same shape and the pinned accessor and getter.

  Anything else goes to `fs_typedarray_intrinsic_length`. That function's
  getter lookup is replaced by the protector below.
- **The protector** (`fs_typedarray_length_intact`, pinned on first use by
  `fs_typedarray_length_pin`, the same pattern as the array iteration and
  species protectors):
  - It holds the pinned %TypedArray%.prototype and, for a compact map, its
    shape and `length`'s slot; for an entries map, the `length` record and
    its index. It also holds the accessor and the intrinsic getter.
  - Redefining, deleting or replacing `length` changes the shape (shapes
    are immutable transitions), the slot's accessor, or the record or its
    index.
  - The first read that sees any such change turns the protector off for
    good, and reads take the general lookup from then on.
  - An own `length` on an instance, or on a kind or other direct prototype,
    and a different prototype chain fail the per-read checks only.
  - Another realm's %TypedArray%.prototype is not the pinned one.
- **Length cases that read the buffer each time.** Detached,
  length-tracking and out-of-bounds views go through
  `fs_typedarray_live_length`. So does external storage after the host
  detaches it, since detaching replaces the storage and marks the record
  detached.
- **The miss path** (the interpreter's reads) takes the same two checks for
  a typed array's `length`. It does so after the view-method return, so
  that DataView method reads keep their cost; before that the checks cost
  them 6 instructions.
- **The compare.** `late_cleanup` turns `cast_ref_to_i32_bool` of a
  comparison's pair helper (`$fs_pair_{op}_{inputs}_value`) into
  `i31.get_u`, as it already did for the comparison functions. A pair
  helper's result is that comparison's i31 boolean.

### Measured

Instructions per element or per read.

**Native, Uint8Array** (Int32 and Float64 alike):

| Loop shape | Before | After |
|---|---|---|
| `i < v.length` in a function | 639 | 458 |
| at top level | 875 | 744 |
| length hoisted | 207 | 207 |
| `v.length` in the condition, no element read | 462 | 281 |

**Interpreter** (tier threshold inf): in a function 1,179 → 1,049; length
only 938 → 808. Tiered is the same: the loop does not tier up.

**Single reads:**

| Read | Before | After |
|---|---|---|
| `ta.length` | 444 | 313 |
| `if (i < ta.length)` | 489 | 309 |
| `a.length` (Array) | 83 | 83 |
| `if (i < a.length)` (the compare cleanup) | 124 | 109 |
| `str.length` | 151 | 152 |
| `o.length` (plain object, two more tests) | 116 | 122 |
| `arguments.length` | 392 | 393 |

**Sweep rows** (`length|write-read|DataView`, native and interpreter): all
within 1%, `call.function-length-read` +0.5%. The typed-array sweep has no
row that reads `length` in its loop.

**Workloads** (instructions):

| Workload | Change |
|---|---|
| app-typedarray | 4,498.5M → 4,204.3M (−6.5%) |
| zoo-navier-stokes | 2,533.1M → 2,518.2M (−0.6%; it uses plain Arrays) |
| app-objects | −0.06% |
| app-json | −0.14% |
| app-functional | −0.23% |
| tooling-prettier | +0.02% |

### What remains

A typed length read still costs about 250 instructions. The time goes to
the failed Array and string casts in the entry, the cast and the call into
the typed function, the protector's loads, and the pair-compare call. A
per-site cache keyed on the receiver's kind would remove most of it.

`byteLength` and `byteOffset` (typed arrays) and a DataView's `byteLength`
cost about 1,000 per read. They are generic named reads, served through
`fs_read_view_named_at` and a getter call. That is not the length site, so
it is not the same small change. The same protector, generalized to a table
of pinned intrinsic accessors, would serve them.

DataView method reads (`dv.getInt32`) also miss on every call, about 600
instructions each, which is the larger gap on DataView-heavy code.

## DataView method reads and view accessors

### Why a DataView method read missed on every call

- **Native.** `dv.getInt32(...)` reads its method at a method site,
  `fs_read_method_at` (src/lookups.rs). That entry takes an Object holding
  an internal value only if `fs_plain_object_value` says the value is plain,
  and a DataView's record is a Uint8ArrayRecord, which it did not. So every
  call went to `fs_read_named_property_miss` →
  `fs_read_view_named_at` → `fs_read_view_method_at` (the site's mark −5
  holder record) → `fs_read_holder_at`. The hit was served, but it went
  through the miss path's frame and tests each time.
- **Interpreter.** The interpreter reads methods through named sites
  (`fs_read_named_property_at`). Those send every Object with an internal
  value to the miss path, by design, and it went the same way.
- **Accessors.** `byteLength` and `byteOffset` (typed arrays and DataViews)
  and `buffer` went further: their holder record fails, because they are
  accessors. The read then went to `fs_read_named_property_slow` → the
  prototype walk → `fs_call_getter`, about 1,000 instructions.

### What changed

- **A DataView is a plain object.** `fs_plain_object_value` returns 1 for a
  DataView: it is an ordinary object for every key. So its method reads hit
  the method entry's plain-object site cells in line, as a class instance's
  method does: the receiver's shape and the holder's live slot at the hint.
  - The invalidation rules are the plain-object rules. A method redefined
    or deleted on DataView.prototype, an own property, or a changed
    prototype each gives another shape or another key at the hint.
- **Recording a DataView's cells.** In the miss path, a DataView's named
  read goes through `fs_read_dataview_named_at`:
  1. the site's depth-1 record of a data property;
  2. the accessor table;
  3. the record's general read, or a new record (`fs_read_inherited_fill`).

  A DataView's recorded reads are dispatched from `fs_read_view_method_at`'s
  mark test (a positive mark is a shape, and only a DataView makes one), so
  typed-array reads pay one compare.
- **Typed-array holder records** store the kind prototype's shape (site
  + 12) when the record is made and the shape lacked the name. Reads compare
  that shape instead of the key filter. The filter's false positive
  (Uint8Array.prototype's base64 and hex methods gave `slice` one) had sent
  every Uint8Array `slice` read to the general lookup.
- **The view accessor table** (`fs_view_accessor_read`, ids 0–6): a typed
  array's `length`, `byteLength`, `byteOffset` and `buffer`, and a DataView's
  `byteLength`, `byteOffset` and `buffer`, answered without the getter call.
  - Conditions: the receiver has no own properties; a typed array's
    ordinary kind prototype lacks the name (the key filter, confirmed by a
    slot lookup); and the holder is this realm's %TypedArray%.prototype or
    DataView.prototype.
  - **Pins** (`fs_view_accessor_intact`, ViewAccessorPin): the holder's
    shape, the accessor's slot and the accessor, and the intrinsic getter
    (recorded at set-up in `fs_view_getters`). A changed shape, accessor or
    getter means the accessor is pinned again if it is still the intrinsic
    one (an unrelated new method, say). Otherwise the read takes the general
    lookup.
  - **Values** are the getters': live lengths for detached,
    length-tracking, out-of-bounds and shared views; a DataView's TypeError
    when detached or out of bounds; external storage after the host
    detaches it.
- `fs_read_method_at` and `fs_read_named_property_at` are unchanged.

### Measured (instructions)

**DataView loops, `getInt32` / `setInt32` / `getFloat64` / `setFloat64`:**

| Mode, buffer | Before | After |
|---|---|---|
| native, 64 KiB | 687 / 681 / 720 / 692 | 524 / 518 / 557 / 529 |
| native, 4 MiB (linear storage) | 754 / 764 / 755 / 748 | 591 / 601 / 592 / 585 |
| library probe (unit), external | 1,083 / 1,163 / 1,100 / 1,114 | 841 / 922 / 858 / 872 |
| library probe (unit), ordinary | 887 / 937 / 937 / 915 | 645 / 694 / 695 / 672 |
| interpreter and tiered | about 1,515–1,720 | within +0.5% |

**Accessor reads, native / interpreter:**

| Read | Before | After |
|---|---|---|
| `byteLength` | about 1,045–1,096 / 1,350–1,400 | 613–658 / 918–962 |
| `buffer` | about 960–1,033 / 1,265–1,338 | 562–584 / 866–888 |
| Uint8Array `byteOffset` | 1,081 | 715 (its own filter false positive costs one slot lookup) |

**Sweep** (`^typed\.|length-read|method`, native and interpreter, 192
rows): none worse than +0.7%. DataView `getInt32` −26%, `setFloat64` −29%,
Uint8Array `slice` −16% native and −14% interpreter.

**Workloads:** app-typedarray 4,204.3M → 4,172.9M (−0.75%). The four
controls are within −0.05% to −0.01%. Plain-object method and `length`
reads are unchanged; Map and Date method calls are +2 to +3.

### Tried and dropped

All of these are register-allocation or call-layer effects, measured on the
loop rows:

- **A typed-array branch in `fs_read_method_at`** saved typed-array calls 54
  and cost plain method calls 4.
- **Redirecting the read entries' miss tails to a dispatcher**: units got
  their own copy, the inliner inlined it into the entry, and the entry was
  then no longer inlined into its callers.
- **A view test at the top of the miss function** cost Map reads 22.
- **An extra call layer** in the view path costs about 40 instructions per
  read.
- **A DataView test before the typed record** cost typed-array method reads
  16.

### The per-site kind cache for `length`

It does not fall out of this mechanism. The `length` sites' remaining cost
is the failed Array and string casts in their entries, ahead of the typed
test. A kind recorded in the site's cell and tested first would skip them,
but a test before the Array case costs the Array path its registers: one
more saved register cost Array reads 3–4 in the `length` round. Doing it
needs a separate entry for sites that have seen a typed array, chosen when
the site is rewritten, which the compiler cannot know statically.
