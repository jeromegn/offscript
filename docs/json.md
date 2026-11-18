# JSON.parse and JSON.stringify in the runtime

Lane: json-native. Status: implemented, measured against trunk `ccc95cc`
(`36ef4e4` for the gate scripts).

## Problem

`JSON.parse` was JavaScript (`src/ecmascript/json.js`) reading the text one
character string at a time, with a closure per call and a node per value
when a reviver was given; `JSON.stringify` built an array of pieces per
container and joined them. Pages parse and stringify JSON constantly (API
responses, configuration blobs, state hydration). On trunk, parsing cost
2,100 to 26,000 instructions per input byte, 25 to 110 times QuickJS-NG's,
and a 465 KB API response allocated 126 MB per parse (measurements below).

## JSON.parse

`fs_json_parse(text, track)` (`vendor/jawsm/src/wasm.rs`) parses in one pass
over the source string's own storage: `StringBytes` or `StringChars` after
flattening a rope, never copied. A third source kind is the compiler's UTF-16
text of a large literal in linear memory (below). The cursor and the source
live in `fs_json_*` globals: parsing runs no user code (ToString of the
argument happens before it starts), so it is never reentered, and every exit,
including errors, clears the references they hold. They are agent-wide
(`src/realms.rs`), so realm records neither copy nor retain them.

- **Containers.** The values of an open array or object wait on one member
  stack (values; for object members also a key offset and, for names
  outside the module's index, the key string; for revivers a node), shared
  by every nesting level. When a container closes, its values move into
  exactly sized storage: an array's elements (`count | 3` slots, which
  Wasmtime's 16-byte rounding gives for free, holes beyond `length` as
  everywhere), an object created with `create_object_literal(count)`. The
  stack keeps at most 4,096 slots per column between parses.
- **Members** are defined in text order with the operations JSON.parse used
  before (`fs_define_literal_named`, or `set_property` with the name for
  offset 0): a compact map for up to 64 known names (the shape key limit,
  docs/object-model.md), otherwise entries. A
  duplicate key keeps its first position and takes the last value;
  `__proto__` is an ordinary own property; integer-like keys are ordered by
  OrdinaryOwnPropertyKeys when enumerated, as for any object. Objects that
  `create_object_literal` makes entries maps (more than 64 members) append
  their entries directly with one temporary
  hash set of keys (`fs_json_define_large`): `propertymap_set` scans the
  entries for every insertion, which made a 4,000-key dictionary quadratic.
- **Keys** of up to 32 UTF-16 units select a Store cache bucket from their
  length and first, middle and last units. All 128 buckets use exact
  comparison after the scanner validates the full spelling. A published key occupies an
  offset and an immediate length. A hit compares the source directly with
  the permanent UTF-16 text in linear memory. Only unresolved keys retain
  a String in their bucket. At object construction, an unresolved key is
  looked up again and can be admitted on an eligible receiver. An exact
  match updates the bucket with its published offset. A later linked unit
  can therefore register any spelling between parses.
- **Strings** without escapes become one allocation of their units, one-byte
  when every unit is below 0x100, with the ASCII flag from the OR of the
  units seen while scanning; slices of at least 32 units and a quarter of
  the source share its array under `fs_string_substring`'s retention rule;
  single characters come from the pool. A string with escapes takes two
  passes from its first backslash: validate and measure, then decode, with
  the runs between escapes copied in bulk.
- **Numbers** accumulate up to 19 significant digits exactly. Integers and
  Clinger's exact cases (mantissa at most 2^53, power of ten at most 22)
  convert directly, others with Eisel-Lemire
  (`fs_decimal_eisel_lemire`), and the rest (more digits, or an undecided
  Eisel-Lemire result) through StringToNumber of the token, which rounds
  correctly. `-0` stays `-0`.
- **Errors** are SyntaxErrors `Unexpected token X in JSON at position N` and
  `Unexpected end of JSON input` (the former message was `Invalid JSON at N`
  with a cursor that was often one unit late). Nesting deeper than 128
  values is a RangeError, as before. The former 16 KB limit on a number's
  length, a guard for a host buffer no longer used, is gone.
- **Revivers.** With a callable reviver, the parse builds a private
  `JSONParseNode` GC record per value, with the parsed value, child records,
  and primitive token offsets into the shared immutable input. Source strings
  are materialized during the reviver walk for unchanged primitives. Child
  arrays and objects have null prototypes, so private bookkeeping never
  consults user-installed prototype getters. The InternalizeJSONProperty
  walk is native too (`fs_json_internalize`, below); json.js only calls it
  with the root holder `{"": value}`.

### Large literals

The big-scripts lane compiled object and array literals of at least 256 JSON
values to `$fs_json_literal` on their JSON text, which a dedicated builder
parsed, calling the JavaScript JSON.parse (captured per realm) for strings
with escapes and for anything unexpected; the literal then went through
this parser with the source in linear memory. Such literals now evaluate
from their values encoded at compile time instead (`$fs_data_literal`,
docs/large-scripts.md), and the parser reads only strings.

## JSON.stringify

After json.js processes the replacer and space arguments exactly as before,
a call without a replacer function or property list goes to
`fs_json_stringify(value, gap)`, which writes plain data into one growable
buffer, one-byte until a unit of 0x100 or more arrives, then two-byte (one
conversion). It handles ordinary objects with own enumerable data properties
(compact shapes directly; entries maps and keys that are array indices
through a collected list in OrdinaryOwnPropertyKeys order), dense arrays,
strings and literals (QuoteJSONString: the short escapes, `\u00XX` for other
controls, `\uDXXX` for lone surrogates, pairs as they are), numbers
(integers below 2^53 written directly, others with the host's shortest
round-trip formatter into scratch memory, no String), booleans, null,
undefined, symbols and functions (skipped or `null`), holes when
Array.prototype has no indexed properties, and indentation.

It returns null, and the general algorithm (below) runs from the start, when
anything on the way could run user code or throw: a `toJSON` own or anywhere
on the prototype chain (Object.prototype, Array.prototype and
Function.prototype are checked once per call), an enumerable accessor,
proxies, wrapper and other exotic objects (Date, RegExp, Map, rawJSON),
BigInt, a cycle or the nesting limit (the general path throws the TypeError
or RangeError). Nothing observable happens before that point, so starting
over is exact. A result whose buffer would waste more than a quarter of its
capacity is copied to exact storage.

### The general algorithm in the runtime

Everything else (a replacer function, a property list, and values the plain
writer leaves: a `toJSON` anywhere, accessors, proxies, wrappers, rawJSON,
cycles) goes to `fs_json_stringify_general(holder, replacer, list, gap)`
after json.js has processed the replacer and space arguments; json.js no
longer has a serializer. It runs SerializeJSONProperty, -Object and -Array
into the same output buffer as the plain writer:

- Own data properties of plain Objects and dense Array elements are read
  directly; anything else (getters, proxies, holes the prototype chain
  fills) through the generic Get. Keys come from the shapes' shared name
  lists (`fs_own_enumerable_names_shared`) or, for other objects, from the
  Object.keys path; array keys become strings only when a toJSON or
  replacer call needs them.
- `toJSON` is looked up only when the value's own map or its chain may have
  one (`fs_json_chain_has_tojson` and the cached prototype state); then it
  and the replacer are called with the right holder, key and value.
- A member is written once: separator, key and colon go out before its
  value is known and are cut back if the value is undefined. Without a
  replacer or list, a container that is plain data is written by
  `fs_json_write` from its depth, as stringifyAt did; its failure leaves
  nothing (the output and member stack are cut back).
- The objects being serialized are `fs_json_stack[0 .. depth)`: the plain
  writer's cycle test sees them, and the general path throws the same
  TypeError, RangeError (nesting limit 128) and BigInt TypeError as json.js.
- Guest code (getters, proxy traps, toJSON, the replacer, wrappers'
  valueOf and toString) runs through `fs_json_guest`, which sets the
  writer's globals (output buffer, gap, stack, member stack positions)
  aside for the call and restores them after it or after its exception:
  the guest may call JSON.stringify or JSON.parse, which reuse them. After
  any such call the intrinsic prototypes' toJSON state is recomputed before
  its next use, since the guest may have added one.

`JSON.parse(text, reviver)` walks the parse nodes with
`fs_json_internalize`, the steps of json.js's internalize in the same
order: the value is read when its turn comes (earlier reviver calls may
have changed it), the node's source text is used only while the value is
still the parsed one, children are walked before their container, an
undefined result is deleted (Reflect.deleteProperty) and other results
defined in place (the CreateDataProperty fast paths, else
Reflect.defineProperty with a `{value, writable, enumerable, configurable}`
object). The parse has released its globals before the walk starts, so a
reviver may parse or stringify again.

## Measurements

Instructions in user space (`perf stat -e instructions:u`) of N iterations
minus zero, divided by the input (parse) or output (stringify) bytes, on
CPU 30 of a shared Ryzen 9 7950X; the runner warms each script's native-code
cache first, and counts repeat within 0.1%. Allocation is the GC heap's
growth per iteration with a heap large enough that nothing is collected.
The documents (generated deterministically, identical text on both
engines): `small` an 86-byte record; `api` 1,000 user records with nested
objects, tags, nulls and decimals (465 KB); `numbers` 20,000 mixed integers,
decimals and exponents (275 KB); `strings` 4,000 strings with escapes and
non-ASCII, a two-byte source (104 KB); `deep` 200 copies of 100-level
nesting (110 KB); `dict` one object of 4,000 dynamic keys (199 KB). QuickJS-NG
is the bowser build (`scripts/build-quickjs-ng.sh --bowser`).

Instructions per byte, trunk `ccc95cc` -> this branch, and QuickJS-NG;
allocation per call:

| Document | Bytes | Parse | QuickJS | Allocated | Stringify | QuickJS | Allocated |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| small | 86 | 12,637 -> 287 | 208 | 39.2 KB -> 0.7 KB | 2,850 -> 343 | 348 | 4.8 KB -> 0.5 KB |
| api | 465,216 | 6,362 -> 133 | 122 | 126.2 MB -> 1.82 MB | 1,461 -> 127 | 208 | 16.8 MB -> 1.05 MB |
| numbers | 275,177 | 12,479 -> 117 | 114 | 165.4 MB -> 1.01 MB | 1,578 -> 188 | 249 | 11.0 MB -> 1.31 MB |
| strings | 104,403 | 2,079 -> 160 | 76 | 8.4 MB -> 0.39 MB | 811 -> 104 | 135 | 2.6 MB -> 0.54 MB |
| deep | 109,691 | 25,862 -> 264 | 406 | 123.2 MB -> 1.91 MB | 24,021 -> 806 | 967 | 32.8 MB -> 0.28 MB |
| dict | 199,068 | 11,179 -> 242 | 165 | 84.7 MB -> 1.46 MB | 5,867 -> 153 | 259 | 10.2 MB -> 0.52 MB |

What a parse still allocates is, by construction, the result's objects,
strings and numbers plus the member stack's growth (no per-unit strings,
closures or nodes without a reviver); a stringify allocates its output
buffer's growth and the result.

Peak RSS of the whole process (default 2 MiB initial heap, warm native-code
cache): four parses of `api` 38 -> 30 MiB, 20,000 parses of `small` 24 ->
24 MiB (QuickJS-NG: 13 MiB). The GC lane's round trip (`bench/gc/json.js`
on the perf-gc branch: stringify and parse back 300 records): 519 M -> 13.8 M
instructions per round trip (QuickJS-NG 16.0 M), and 16.9 MB -> 0.47 MB
allocated.

Without collections (an 8 GiB heap), a value costs 400-700 instructions:
`true` 405, a five-digit integer 701, a 17-digit decimal 1,929 (4,886
before Eisel-Lemire's product lost its three limb arrays, below), a
five-unit string 980. Allocation dominates: one small allocation costs
about 190 instructions (a DSL string literal, which is an
`array.new_fixed`, cost that much per `true` before it was removed).

The Eisel-Lemire product (`fs_decimal_eisel_lemire`) multiplied 16-bit
limbs held in three `I32Array`s allocated per call; it now keeps 32-bit
columns in i64 locals, with the same ambiguity tests and rounding.
`Number()` uses the same routine (its speed was not measured separately).

Performance gate (`scripts/perf-gate.py --cpus 20,21 --repetitions 1`
against trunk `ccc95cc`): Zoo instructions -0.5% (raytrace) to +0.0%,
compile instructions -0.7% to -0.8%, outputs +0.1% (minimal program
917,145 -> 918,333 bytes), `string-append.scaling` 4.05. Timed scores
moved -31.7% (splay, one sample on a loaded host, its instructions -0.1%)
to +1.1%; the merge queue reports scores without gating on them.

## Correctness

- built-ins/JSON in Test262: 332 of 332 variants pass in both compiler
  configurations; with built-ins/Proxy, Number, parseFloat, Reflect and
  language/literals/numeric, 2,334 of 2,334 in the shipping configuration,
  none changed against the trunk statuses. The stratified sample: 559 of
  559.
- `tests/js/json-native.js`: parsing (whitespace, every number shape, `-0`,
  long and extreme numbers, escapes, both string layouts), objects
  (duplicates, integer keys, `__proto__`, more than 16 members with
  duplicates and index keys), errors, nesting limits, revivers (order,
  deletions, sources, mutation), and stringify (lone surrogates, escapes,
  two-byte output and gaps, key order, holes, frozen arrays, class
  instances, indentation) together with every case that must leave the
  plain path (Date, own and inherited toJSON, getters, wrappers, rawJSON,
  proxies, functions with toJSON, BigInt with and without toJSON, cycles,
  replacers, Object.prototype.toJSON, indexed Array.prototype properties).
  Its expectations agree with QuickJS-NG except the nesting limits and the
  source of a duplicate key, which keep trunk's behavior.
  `tests/js/json-literals.js` covers the literal path.
- Number conversion: 135,000 generated decimals (random doubles in shortest,
  17- and 16-digit forms, random 1-19 digit mantissas with exponents from
  -345 to 310, halfway points at 17 to 25 digits, edge values) give the
  correctly rounded double, checked bit for bit against Python's `float`,
  through `Number()`, top-level `JSON.parse` and array elements. 120,000
  formatted values match `String()` and round-trip.

### A Proxy key fix

Removing the JavaScript parser removed the runtime's only literal `'1'`, so
`"1"` became a name outside the module's index, and the trap of a Proxy
read through `holder[key]` received `undefined`: `get_property_value` and
four siblings passed `offset_to_string(0)` to the Proxy instead of the name
the caller left in `current_string_lookup`. They now use `fs_name_text`.
Trunk fails `tests/js/proxy-unindexed-keys.js` for any key built at run time.

## Code size

The JavaScript parser and its closures are gone, so the native code is
nearly free: a minimal program (`print(1)`) is 918,258 bytes against
917,145 (+0.12%); the separately compiled runtime is 1,423,824 bytes against
1,420,882 (+0.21%), and its native code 11,628,624 bytes against 11,586,880
(+0.36%).

## Remaining costs

- Every value is an allocation (two for a string, three for an object), and
  in the CLI's 2 MiB heap collections, which copy the live set and the
  runtime's start-up objects, are a quarter of a small document's parse.
  Each GC array read costs about 20 instructions of null, length and heap
  bounds checks in Wasmtime's code, which sets the floor per source unit.
- Objects with more than 64 members, or with names outside the module's
  index, use entries maps whose lookups and insertions scan linearly, and a
  per-object interner; JSON dictionaries pay that on every later access. An
  indexed map for large objects is an object-model change.
- Non-integer numbers cross into the host to be formatted; a Wasm shortest
  formatter (Ryu or Schubfach over the Eisel-Lemire table) would remove the
  crossing.
- Values with a `toJSON` (Dates, notably), accessors and replacer
  functions take the native general algorithm (above,
  docs/runtime-builtins-app.md, round 3); what remains is the guest calls
  themselves and the plain writer's per-unit costs.
- Nesting stays limited to 128 levels in both directions, as before; the
  parser's recursion would allow more.
