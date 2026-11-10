# String representation

Lane: strings. Status: implemented (stages at the end), measured against trunk `6fac1e7`.

## Problem

At `6fac1e7` a runtime string primitive is `struct String { data: I32Array,
length: i32 }` (plus `length_box` in the shipping configuration): one 32-bit
array slot per UTF-16 code unit. Literals are `StaticString { offset, length }`,
UTF-16 in linear memory. Every concatenation (`add_strings` and its literal
variants) allocates an array of the combined length and copies both sides, so
building a string by repeated `+=` is quadratic, and every unit costs 4 bytes.

Measured on that trunk (`target/test262/ferroscript run`, guest `Date.now()`
deltas, CPUs 16-17 of a shared Ryzen 9 7950X):

| Workload | Time |
| --- | ---: |
| `s += 'x'`, 10,000 times | 109 ms |
| `s += 'x'`, 100,000 times | 6,753 ms |
| `s += 'x'`, 1,000,000 times | not run (quadratic: about 11 minutes extrapolated) |
| `out += \`<li class="${name}">${i}</li>\``, 100,000 times | 64,215 ms |
| `JSON.stringify` of 20,000 small objects, 3 times | 935 ms |
| `parts.join(',')` of 200,000 strings, 5 times | 29 ms |
| `charCodeAt` over 1.08 M units | 711 ms |
| `s = 'x' + s`, 20,000 times | 439 ms |
| 100,000 `o['k' + (i % 1000)] = i` | 448 ms |
| Live heap: 300,000 27-unit strings plus a 90,000-unit string | 52.8 MB |

## Representation

```
type StringBytes = [mut i8];        // one-byte (Latin-1) code units
type StringChars = [mut i16];       // two-byte (UTF-16) code units
struct StringRope {                 // an unflattened concatenation
    left: anyref,                   // String or StaticString, never empty
    right: anyref,
    info: i32,                      // bit 0: some leaf is two-byte; bit 1: all leaves ASCII; bits 2..: depth
}
struct String {
    data: mut anyref,               // StringBytes | StringChars | StringRope
    info: mut i32,                  // flat strings only (0 for a rope), below
    length: i32,                    // code units; never changes
    length_box: mut Nullable<Number>,  // shipping configuration (string_lengths.rs)
}
```

`info` of a flat string:

| Bits | Meaning |
| --- | --- |
| 0-28 | `start`: index of the first unit in `data` (slices) |
| 29 | ASCII: every unit is below 0x80 (one-byte strings only; set conservatively) |
| 31 | owner: no other string uses `data[start + length ..]` (extensible append) |

The kind is the type of `data`: `ref.test StringBytes`, then `StringChars`,
otherwise a rope. A string's code units are `data[start .. start + length]`
whatever the array's own length; code reads `length` from the struct, never
`array.len`. `StaticString` is unchanged: literals stay in linear memory and
are only copied when a result needs them.

Code-unit semantics are exact: a one-byte unit is zero-extended
(`array.get_u`), a two-byte unit is any 16-bit value, including lone
surrogates. A string is stored one-byte when all its units are below 0x100
and its producer knows that before allocating (concatenation and slices of
one-byte strings, numbers, JSON punctuation, literals checked when converted).
A producer that discovers a unit of 0x100 or more while writing one-byte
output switches to two-byte, copying what it already wrote once.

### Memory per string

Wasmtime's copying collector rounds every object to 16 bytes after a 16-byte
header; arrays add a 4-byte length.

| String | Before | After |
| --- | ---: | ---: |
| struct | 32 B | 32 B (four 4-byte fields) |
| 1 unit | 32 + 32 B | 32 + 32 B (single ASCII characters are pooled) |
| 27 one-byte units | 32 + 128 B | 32 + 48 B |
| n one-byte units | 32 + ⌈(20 + 4n)/16⌉·16 | 32 + ⌈(20 + n)/16⌉·16 |
| n two-byte units | same | 32 + ⌈(20 + 2n)/16⌉·16 |
| rope node | — | 32 + 32 B per concatenation that made one |

An owner's array has up to 50% spare capacity (below), so a string built by
appending retains up to 1.5x its units until it dies.

## Operations and cost

Let n be the result's length.

**Concatenation** (`fs_string_concat(a, b)`, used by `+`, `+=`,
`String.prototype.concat`, template literals and the runtime):

1. If either side is empty, the other is the result (converted to `String` where
   the caller needs that type).
2. If `a` is a flat owner whose array has room and the right kind, `b` is
   written into the spare capacity and the new string, sharing the array,
   takes over ownership; `a` keeps its view `data[0 .. |a|]`, which no write
   touches. O(|b|).
3. If n < 64, an exact flat copy. O(n), and small.
4. If `a` is flat (or a literal) and `|b| <= |a|`, a new owner array with
   capacity n + n/2 + 16 receives both sides. O(n) once; later appends to the
   result take step 2. Growth is geometric, so a run of k appends copies
   O(n + k) units in total.
5. Otherwise a rope node: O(1). When the depth would exceed 1,024, the new
   string is flattened at once, bounding pointer chasing and the nodes a chain
   of tiny prepends can accumulate (at most 1,024 nodes of 64 bytes per chain).

So `s += piece` is amortized O(|piece|), `s = piece + s` is O(1) per step plus
one O(n) flatten per 1,024 steps, and `'(' + s + ')'` builds rope nodes.
Template literals evaluate their parts and concatenate them in one call:
one exact allocation per template, rather than one copy per part.

**Flattening** happens when an operation needs the units of a rope. It walks
the rope iteratively with an explicit stack: it descends into the shorter
child and pushes the longer one, so each pushed entry at least halves the
remaining length and the stack never exceeds 32 entries, however deep the
rope. Recursion is never used. It allocates the result once (two-byte if any
leaf is), copies each leaf with `array.copy` where the kinds match, and then
replaces the rope's `data` with the flat array, so the String object itself
caches the flat form and no later operation walks it again. Rope children met
during the walk whose length is at least a quarter of the result become
slices of the new array as well, so reading an intermediate string of a `+=`
chain later does not walk its subtree again; smaller children stay ropes (a
small view must not retain a large array). Flattening never runs user code.

Operations that flatten: indexing and `charAt`/`charCodeAt`/`codePointAt`/`at`,
search (`indexOf`, `includes`, `startsWith`, ...), slicing, comparison and
equality when identity and length do not decide, hashing and use as a property
key, `ToNumber`/`ToBigInt`, case mapping, normalization, RegExp matching,
`JSON.parse`, iteration, and host crossings. Operations that do not:
`length`, concatenation, `typeof`, `ToString` and `ToPrimitive` of a string,
`ToBoolean`, storing and passing the value, `===` against a non-string or a
string of different length or the same object.

**Slices** (`substring`, `slice`, `substr`, `split` pieces, RegExp captures):
a slice of a flat string shares its array when it has at least 32 units and at
least a quarter of the array's length, and its start fits in 29 bits;
otherwise it is copied. A view therefore retains at most 4x its own units. A
slice is never an owner.

**Copying units.** In Wasm GC each unit copied with `array.get`/`array.set`
costs about 21 instructions (a bounds check and a heap-range check on each
side); `array.copy` is a libcall of about 60-70 instructions whatever the
length; narrowing a literal's UTF-16 units from linear memory costs about 8
per unit. Join and template literals therefore copy a one-byte part with
`fs_bytes_put` (units one by one up to three, `array.copy` above) and a
literal with `fs_memory_put`, writing into a one-byte result directly;
two-byte results and ropes use `fs_string_write`
(docs/runtime-builtins-app.md, round 4).

**Relational comparison** (`<`, `>`, `<=`, `>=`) of two strings calls
`fs_text_compare` directly, without IsLessThan's ToPrimitive steps.

**Equality** (`===`, `==`, `SameValue`, `Map` keys): same object, then length,
then a unit loop specialized for one-byte/one-byte, two-byte/two-byte and mixed
operands, and for literals in memory.

**Hashing and property keys**: names known at compile time are data offsets,
as before, so property access with a literal name never touches a string. A
dynamic string used as a key is flattened and hashed with FNV-1a over its code
units (so both kinds of the same text hash equally) to probe the compile-time
name index. That index has exactly two 8-byte slots per name (load factor
1/2) and starts a probe at the high half of hash * size, so its size grows by
16 bytes per name instead of doubling at powers of two. A name that is not in
it goes to the object's interner: below 8 names a scan comparing stored hashes
first, from 8 names an open-addressing index of entry positions (at most half
full, rebuilt from the stored hashes when it grows or a deletion moves
entries). Method lookups on String wrappers skip building the name unless it
is `length` or starts with a digit.

**Indexing and `charCodeAt`**: one type test of `data` and an
`array.get_u`; single ASCII characters come from a 128-entry pool.

## Host crossing

The in-browser host stores DOM text in UTF-8 (Blitz). Today `br_encode`
(`src/browser/mod.rs`, uncommitted) calls `ToString`, reads `$String $data` as
`I32Array` and encodes UTF-8 one code point at a time into a 64 KiB staging
area of linear memory; `br_decode` copies bytes into an `i8` array and decodes
it with `fs_http_utf8_decode`. With this representation:

- One-byte strings are Latin-1, so bytes 0x80-0xFF are not UTF-8. The
  explicit ASCII flag (bit 29 of `info`) marks one-byte strings whose units
  are all below 0x80; producers set it when they know it (ASCII inputs to a
  concatenation, numbers, base64/hex, literals scanned on conversion, slices
  of ASCII strings) and leave it clear otherwise, so a clear flag only means
  "not known to be ASCII". Two-byte strings never carry it.
- A string with the flag is already UTF-8. The guest helper
  `fs_string_ascii_bytes(value) -> anyref` returns its flattened `StringBytes`
  array, whose units start at `fs_string_start(text)`, or null; a host import
  taking `(ref $StringBytes) start length` copies it with one `memcpy`
  (`ArrayRef::copy_to_i8_slice`/`to_i8_vec_range`, which the vendored
  Wasmtime already has) and needs no validation. Other strings take the
  existing UTF-8 encoder, which reads units through `fs_string_code`.
  `print`, `console.log` and the HTTP encoder (`fs_http_utf8_encode`)
  already take this path in the guest.
- In the other direction, host text that `is_ascii()` (a SIMD scan) becomes a
  one-byte string from its bytes with `ArrayRef::new_from_i8_slices` and
  `fs_string_from_ascii_bytes(bytes, length)`, which sets the flag without
  copying or scanning again. In the guest, `fs_http_utf8_decode` checks for
  ASCII input and copies it with `array.copy` (`fs_ascii_bytes_string`).
  Other text is decoded as today.
- The UTF-8 form is not cached on strings: for ASCII strings the units already
  are the bytes, and caching for others would add a field to every string for
  a case (non-ASCII text crossing repeatedly) that has not been measured.

The browser host's raw helpers must change when this lands, because
`$String $data` is no longer an `I32Array`. In `br_encode`
(`src/browser/mod.rs`), drop the `$data` local and replace

```
local.get $value call $ToString local.tee $text struct.get $String $data local.set $data
...
local.get $data local.get $i array.get $I32Array local.set $cp
...
local.get $data local.get $i array.get $I32Array local.set $low
```

with `local.get $value call $ToString local.set $text` and
`local.get $text local.get $i call $fs_string_code` for both reads, or take
the ASCII path above first. `br_decode` can stay as it is: it calls
`fs_http_utf8_decode`, which now copies ASCII input in bulk.
`src/http/codecs.rs` makes the same change in this branch.

## RegExp subjects

The engine matches UTF-16 (`Ucs2Input`/`Utf16Input`) in its own linear
memory, so subjects are copied into it once per distinct subject
(`fs_regex_write_units`). With this representation the copy is a loop over
the flattened array specialized by kind: for one-byte subjects it reads one
byte per unit instead of a 4-byte slot, and literals still copy from memory.
Wasm has no instruction that copies a GC array into linear memory, so the
copy stays one store per unit; a Latin-1 input mode in the engine would halve
those stores and is left for the RegExp lane.

## Stages

Each commit keeps the unit tests, both `js_regressions` configurations and the
shipping-configuration Test262 selections green.

1. This design and a live-heap probe (`string_memory_probe`).
2. `i16` arrays in the `wasm!` DSL.
3. One-byte and two-byte storage, the ASCII flag, kind-specialized readers;
   cold producers that compute arbitrary units still fill an `I32Array` and
   convert it once (`fs_string_from_prefix`), cold parsers widen once
   (`fs_string_units`).
4. Owner appends, ropes and iterative flattening, one-allocation template
   literals, fast paths for unit access, search, join and JSON quoting, and
   the performance gate's scaling guard.
5. Hashed per-object interners.
6. The name index sized by its name count.
7. Slices with the retention bound and the host-crossing helpers.
8. Faster join, split, JSON building and `===` (follow-up, below).
9. Bounded spare capacity and compacted interned names.

## Measurements

Instructions in user space (`perf stat -e instructions:u`) of each workload
inside a function, minus a run with only its setup, on CPUs 16-17; counts
barely depend on load. Trunk is `6fac1e7`.

| Workload | Trunk | This branch |
| --- | ---: | ---: |
| `s += 'x'`, 10,000 times | 1,674 M | 20 M |
| `s += 'x'`, 100,000 times | 94,738 M | 164 M |
| `s += 'x'`, 1,000,000 times, then `charCodeAt` | not run (quadratic) | 1,390 M |
| 20,000 appends, each followed by `charCodeAt` | 7,189 M | 145 M |
| 20,000 template appends `out += \`<li class="${n}">${i}</li>\`` | 28,297 M | 297 M |
| `s = 'x' + s`, 20,000 times | 7,071 M | 57 M |
| `join(',')` of 200,000 short strings, 5 times | 759 M | 1,171 M |
| `join(',')` of 20 strings, 50,000 times | 1,299 M | 1,239 M |
| `JSON.stringify` of 20,000 small objects, 3 times | 13,882 M | 15,303 M |
| `charCodeAt` over 108,000 units, 3 times | 1,396 M | 1,370 M |
| 100,000 `substring(i, i + 20)` | 498 M | 453 M |
| 400 `indexOf` over a 900,000-unit string | 15,429 M | 6,319 M |
| `split(' ')` of a 900,000-unit string | 346 M | 629 M |
| 200,000 `===` of equal 9-unit strings | 184 M | 208 M |
| 100,000 `o['k' + (i % 1000)] = i` | 10,971 M | 3,146 M |
| `replace(/-/g)` and `split().join()`, 20 times | 828 M | 915 M |

The single-operation rows that got slower (join of 200,000, split, JSON) are
dominated by collection: the setup leaves a smaller live heap, so the
8 MiB-initial heap grows less and the measured operation collects more often
(with a 1 GiB initial heap the large join costs 150 M per join on trunk and
174 M here). The same effect drives the Zoo `splay` row below.

Live heap after collection (`string_memory_probe`, over an empty program):
300,000 27-unit strings plus a 90,000-unit string: 52.8 MB on trunk, 25.3 MB
here.

Performance gate (`scripts/perf-gate.py`, CPUs 16-17, against `6fac1e7`):
every Zoo workload's instructions are within -1.8% to +0.0% except
`splay`, outputs grow 0.2-0.5% (a minimal program carries 3.7 KB more
runtime), and `string-append.scaling` is 3.98 (trunk: quadratic, it does not
finish within the guard's timeout). `splay.instructions` measures +63% and
`splay.score` -25%; that is collection scheduling, not string work. Splay's
setup leaves 115 MB live instead of 148 MB, so from the 8 MiB initial heap
the heap reaches only 256 MiB during setup (trunk: 512 MiB) and its last
growth, with two collections, falls in the measured run (trunk: one). With
a 512 MiB initial heap the measured run costs 1.99 G instructions here and
4.50 G on trunk, and over the whole program this branch collects 12 times in
1.28 s against trunk's 13 in 1.48 s.

## Follow-up: operations that were slower

The first stages made join of large arrays, split, `JSON.stringify` and `===`
of short strings slower than trunk, partly through collection timing and
partly through per-piece helper calls. The follow-up removes the latter:

- join of a dense Array whose elements are all strings reads them twice
  (lengths and kinds, then units) instead of collecting them in a temporary
  array; other arrays keep the general path.
- split with a one-unit separator uses the kind-specialized scan alone, and
  pieces of at most 16 units are copied inline (`array.copy` is a memmove
  call).
- `JSON.stringify` wraps arrays and objects, and joins a key and its value,
  with template literals: one exact allocation per piece.
- `===` tests strings right after numbers and objects; two flat one-byte
  strings are compared in `fs_string_equals` itself, and views of one array
  at one start are equal at once. Ropes, two-byte and mixed operands take
  `fs_string_equals_slow`.

Instructions against trunk `324fdf6`, starting heap 8 MiB / 1 GiB:

| Workload | Trunk | This branch |
| --- | ---: | ---: |
| `join(',')` of 200,000 strings, 5 times | 729 M / 731 M | 568 M / 571 M |
| `split(' ')` of a 900,000-unit text | 502 M / 324 M | 343 M / 225 M |
| `split(' ')`, 10 times | 3,410 M / 3,113 M | 2,890 M / 2,119 M |
| `JSON.stringify` of 20,000 objects, 3 times | 12,915 M / 10,666 M | 12,713 M / 10,276 M |
| 200,000 `===` of equal 9-unit strings | 169 M / 170 M | 170 M / 160 M |
| 200,000 `===` of equal 205-unit strings | 2,169 M / 2,170 M | 1,966 M / 1,967 M |

**Spare capacity.** An append buffer keeps 50% spare capacity below 64 Ki
units and 25% above, so a long-lived result wastes at most a quarter of its
units while appends stay amortized linear (the perf gate's scaling ratio is
4.11). Names that an object's property map interns, which live as long as the
object, are stored compacted (`fs_string_compact`): a key retains no more
backing bytes than an exact copy would allocate. A buffer or slice within
that same eight-byte GC allocation bucket can be reused; larger backings
are copied. This preserves the bound while avoiding an array and wrapper
allocation when alignment padding already pays for the unused units.
There is no hook for other long-lived values (a builder result stored in an
object or array keeps its capacity), because checking every property store
would tax all code. Live heap: 200,000 template appends plus 2,000 keys built
by appending 7.77 MB -> 6.29 MB; a 2.3 M-unit appended string with 100,000
small strings and their JSON 12.23 MB -> 11.99 MB.

**A Latin-1 RegExp input mode** was measured before being built: in a
`replace`/`match`/`search` workload over 50,000-unit subjects, copying
subjects (`fs_regex_write_units`) is 0.32% of instructions against about 9%
in the engine's matching. A one-byte buffer needs the same number of stores
(Wasm cannot bulk-copy a GC array into linear memory) and would only halve
the bytes written, while a second `regress` input type would instantiate the
backtracker twice in the engine. It is not worth it.

**One-byte literals in data segments** would halve the UTF-16 literal and
name data (about 40 KB of the 107 KB of segment payload in `print(1)`, so
about 20 KB of a 1.45 MB module) and remove the scan that concatenating a
literal does to choose the result's kind. It changes every `StaticString`
reader (about 80 sites), the compile-time name table and index, and the unit
linker's name tables. The same module carries 1,638 data segments, whose
headers cost more than the encoding would save; merging adjacent segments is
the cheaper size win to take first.

## Remaining costs

- A string built by appending keeps up to 50% (25% from 64 Ki units) spare
  capacity while it lives unless it becomes a property name.
- Rope nodes cost 64 bytes per concatenation that made one; a prepend chain
  holds at most 1,024 of them before it is flattened.
- Producers that compute arbitrary units (case mapping, `fromCharCode` with
  several arguments, escape/unescape, URI and HTTP helpers, normalization)
  fill an `I32Array` and copy it once more into compact storage. Parsers
  (`parseInt`, `parseFloat`, `ToNumber` of strings, BigInt parsing) widen
  their input into an `I32Array` once.
- `StaticString` literals stay UTF-16 in linear memory: concatenating one
  scans it to choose the result's kind. Storing literals one-byte when they
  allow it would remove the scan and halve their data, but changes the name
  table every lookup reads.
- `fs_text_kind`, `fs_regex_string_length` and `fs_string_write` are not
  inlined by Wasmtime; loops that call them per piece pay a call each.
- The RegExp engine still receives UTF-16, one 16-bit store per unit
  (measured above at 0.3% of a RegExp-heavy workload).
