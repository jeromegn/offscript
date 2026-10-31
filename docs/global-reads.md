# Global reads and name-keyed lookups

Status: references that can only resolve in the global environment start
there; scopes with many name-keyed bindings and the global object's property
map have exact key indexes; hole fast paths survive the creation of further
realms. Lane: global-reads. Code: `vendor/jawsm/src/global_names.rs`,
`resolves_globally` in `vendor/jawsm/src/lib.rs`, `fs_global_get`,
`fs_scope_slot`, `fs_global_own_property_index` and `fs_is_intrinsic_prototype`
in `vendor/jawsm/src/wasm.rs`. Regressions: `tests/js/global-reads.js`,
`tests/js/undefined-reads.js`, `tests/js/undefined-shadowing.js`.

## Where name-keyed lookups came from

Every identifier is lowered to `get_variable(scope, name)`, and the binding
optimizer (`src/bindings.rs`) turns the ones it can resolve into Wasm locals
and scope slots. What remains walks the scope chain: `variablemap_get` on each
scope, then the global environment. Measured on trunk `066a045` (release
build, instructions per iteration):

| pattern | cost |
| --- | ---: |
| global read in a function the optimizer handles (its scope is skipped) | about 20 |
| global read from a function that captures 200 `let`s (scope kept by name) | 10,039 |
| global read in a class method | 2,574 (a loop of 1,000,000 calls) |
| global read in a function with try/catch | 1,883 |
| `typeof notDeclared` | 4,499 |
| one of 800 distinct names read from a 5,000-binding function scope | 12,868 per read |
| 16,000 global `var` declarations | 17.4 G in total (1,000: 0.13 G) |

Three causes: a name-keyed walk visits every scope between a reference and the
global environment even when none of them can hold the name; `variablemap_get`
scans a scope linearly whenever its 512-entry slot cache (shared by every
scope, keyed by name) misses, which is every time in a large scope read with
many names, and always for a name the scope lacks; and the global object's
property index (`fs_global_own_property_index`) was a cache of hints whose
misses scanned every global, as `propertymap_set` did for every global write.
The YouTube watch page's base.js top level (a function with tens of thousands
of bindings and try statements) is the third row's pattern at scale: 78% of the
Wasm cycles of a cached visit were `variablemap_get`.

## Starting at the global environment

`global_names::nested_bindings` scans a script once for the names some
declaration binds below its top level: parameters, `var`, `let`, `const` and
function declarations in functions, lexical and function declarations in
blocks, catch parameters, class names (their inner binding shadows the outer
one in the class body), function expressions' own names. Top-level `var` and
function declarations bind on the global object and top-level lexical ones in
the global declarative record, which is where a lookup from the global scope
starts. A script with `with` or a direct `eval(...)` call gets no set.

A reference to any other name, and not to `arguments`, compiles to
`i32.const name; call $fs_global_get` (typeof: `$fs_global_typeof`;
assignments: `$fs_global_resolve_binding`): every environment in between lacks
the name, so the lookup's result is the global environment's. Other scripts
cannot add bindings to this script's function or block environments, and eval
code is compiled without the set. `fs_global_get` reads `global_scope`, the
running realm's, which is the root of every environment of code running in
that realm (calls switch realms, docs/realms.md). It holds the global read
cache's hit inline, so a unit, which calls the runtime through an import, pays
one call.

The scan is conservative where syntax is ambiguous (assignment patterns and
assigning `for` heads count as bindings), and it is per script: a name declared
anywhere below the top level keeps the walk for every reference to it. The
binding optimizer never sees the new calls take `$scope`, so no function loses
its optimization.

## Global property records

The global read cache (two ways per set, 256 sets, in linear memory) holds a
name, an index and the epoch it was filled in. For an object-backed binding
(`var`, function declarations, implicit globals the scope records) a hit used to
re-derive the property from the index: the global object (a cast from
`anyref`), its map, the map's size and shape, its entries array, the entry (a
cast) and its key, about 130 instructions in Wasmtime, where each concrete
cast is a full subtype check and each array element access carries overflow
and bounds checks. `fs_global_read_properties`, a per-realm array of 512
property records parallel to the ways, now holds the property itself: a hit
reads the record, its value and checks it is not an accessor. Lexical entries
keep a null record and their scope slot.

A record stays current because the global object's dictionary map replaces a
property record only in `propertymap_set` and when it is frozen or sealed,
and removes one only in `propertymap_delete`, and all of them change the
epoch (`fs_global_read_replace`, `Object_freeze`'s integrity loop); a
realm switch changes the epoch too, and the array is per realm, so a hit is
always the running realm's current record. Ordinary writes, including those
through the cache (`fs_global_cached_write`), change a property's value in
place. A global that is only assigned, never read, used to miss on
every write (the cache was filled by reads); the slow write now fills it
(`fs_global_write_fill`) under the same conditions as a read.

The array is 512 references (2 KiB plus header) per realm, allocated on the
first fill. A stale record (after an epoch change) keeps its property alive
until the way is refilled: at most 512 per realm.

## Records in the program

The runtime's hit is still a call of about 90 instructions (stack check,
hash and ways, the record array's element access, the accessor test). After
every pass that reads `i32.const name; call $fs_global_get` (typeof, direct
calls, typed calls), src/global_records.rs gives each name the program
reads a reader function, `$fs_global_read_<name>`, and two globals: the
name's record and the epoch it was taken in. The program's reads call the
reader, so a site stays one call, and Wasmtime inlines the reader at hot
sites. A reader whose epoch is current returns the record's value unless it
became an accessor; with a null record (a lexical binding, or a name the
runtime cache does not hold) it is `fs_global_get`. Otherwise it is
`fs_global_get`, after which it keeps `fs_global_record`, the runtime
cache's record for the name, and the epoch. Records are valid for exactly
the epoch, so a record taken in one realm is never used in another; the
globals are agent-wide (src/realms.rs) and each REPL cell owns those of the
names it reads first. Whole programs rewrite their own functions only, not
the runtime's preludes; units rewrite all of theirs.

Assignments take records too. An assignment to such a name resolves its
reference before the right-hand side (`fs_global_resolve_binding`) and later
reads (compound assignments, updates) and writes it through the reference
(`fs_get_binding_reference`, `fs_put_binding_reference`). For a reference
local set from the resolution, the pass gives the name a resolver (a current
object-backed record means the global environment), a reference reader (the
name's reader for the global environment) and a writer: a current record of
a writable data property (flags `WRITABLE` without `IS_GETTER`/`IS_SETTER`,
its value not an accessor) takes the value itself. Any other write is the
runtime's: accessors run their setter, read-only properties are ignored or
throw in strict code, lexical bindings check TDZ and const, an unresolvable
reference creates a property or throws. Outside the current epoch the writer
takes the runtime cache's record afterwards, since a slow write fills it
(`fs_global_write_fill`); within it, a null or non-writable record stays
until the epoch changes.

### What changes a global property

Records are the global object's own `Property` objects, so a change that
keeps the object needs no invalidation, and one that replaces or removes it
changes the epoch:

- `propertymap_set` of an existing key (every `defineProperty`,
  `Reflect.defineProperty`, `defineProperties`, class and object-literal
  definitions on the global object) replaces the record: epoch.
- `Object.freeze` and `Object.seal` replace each record in the integrity loop
  (`fs_freeze_descriptor`, `fs_seal_descriptor`): epoch.
  `Object.preventExtensions` changes no record (new properties take the
  runtime's path, which checks extensibility).
- `propertymap_delete`: epoch. A compact map's records (`fs_materialize_
  propertymap`) are never taken: only dictionary maps fill the cache, and a
  dictionary map stays one.
- In place, on the same object: writes of the value (`set_property_value`,
  the cache's writes), `__defineGetter__`/`__defineSetter__` and accessor
  definitions over an existing data property (its value becomes an
  `AccessorMethod`, its flags `IS_GETTER`/`IS_SETTER`), flag changes. Readers
  test the value for an accessor and writers test the flags and the value
  on every access.

tests/js/global-record-attributes.js exercises each of them.

## Large scopes

`Scope` has an `index` field, null until a lookup in a scope of 32 or more
bindings needs it. `fs_scope_slot` keeps an open-addressed key-to-slot table
covering the first `index[0]` entries; scope entries are only appended, except
by `variablemap_delete` (deletable eval bindings), which drops the index, so
entries appended since are added before a probe and the table answers misses
exactly. Capacity is at least twice the bindings: at most 8 bytes per binding,
for scopes that already hold 8 bytes per binding in their entries. The field
fits in the struct's 16-byte allocation (16-byte header, three 4-byte fields
before), so no scope grows; `src/bindings.rs`'s `struct.new $Scope` passes a
null.

The global object's map gets the same treatment: `fs_global_own_property_index`
is exact for the first `fs_global_property_hints` entries, extended on lookup,
and dropped by `propertymap_delete` of that map. `propertymap_get` and
`propertymap_set` use it for the running realm's global map, so global writes,
declarations and misses no longer scan every global.

## Hole fast paths with several realms

`fs_array_indexed_prototype_clean` (no intrinsic Array.prototype or
Object.prototype has an indexed property, so a hole reads as absent) was
cleared for good when a program created its second realm, because code of one
realm can give another realm's prototypes indexed properties and the checks
only recognized the running realm's. Every realm's two prototypes are now in
the agent-wide `fs_watched_prototypes`, which the invalidation and
`Object.setPrototypeOf` checks consult; creating a realm no longer clears the
flag. Bowser runs each iframe as a realm.

## Measurements

Release builds, user-space instructions, trunk `91d7276` against this branch
on it. Micro cases, per iteration of a loop of 1,000,000 inside a function:

| case | trunk | branch |
| --- | ---: | ---: |
| global read, function capturing 200 `let`s | 10,039 | 1,428 |
| global read in a class method | 2,574 | 1,766 |
| global read in a try/catch function | 1,883 | 1,114 |
| global function call from an IIFE | 568 | 540 |
| `typeof notDeclared` | 4,499 | 1,085 |
| one of 800 names from a 5,000-binding scope (per read) | 12,868 | 764 |
| 16,000 global `var` declarations (whole run) | 17.4 G | 0.12 G |

Benchmark-lane workloads, instructions per iteration (digests unchanged):

| workload | trunk | branch | change |
| --- | ---: | ---: | ---: |
| tooling-typescript-transpile | 25.232 G | 5.191 G | -79.4% |
| tooling-prettier | 37.258 G | 22.329 G | -40.1% |
| app-classes | 1.152 G | 1.049 G | -9.0% |
| app-functional | 1.767 G | 1.659 G | -6.1% |
| micro-global-vars | 0.081 G | 0.077 G | -5.1% |
| app-proxy | 1.657 G | 1.604 G | -3.2% |
| app-generators | 2.505 G | 2.455 G | -2.0% |
| micro-calls | 0.129 G | 0.128 G | -0.8% |
| tooling-acorn | 13.389 G | 13.341 G | -0.4% |
| app-objects | 2.612 G | 2.610 G | -0.1% |
| micro-array-callbacks | 0.052 G | 0.052 G | -0.0% |
| micro-arrays | 0.090 G | 0.090 G | +0.2% |

Perf gate (Zoo, against `91d7276`): instructions richards -1.7%, deltablue and
splay -0.7%, raytrace -0.3%, crypto -0.1%, navier-stokes +0.0%; outputs -0.1%
(the preludes' own global reads are shorter); compile instructions -0.3 to
-0.6%.

## Remaining costs

- Per script, not per reference: one nested declaration of a name, anywhere in
  the script, keeps every reference to it walking. Resolving each reference
  against its own scope chain needs the translator to track Boa's scopes.
- Scopes the binding optimizer keeps by name (lexical, catch and class scopes,
  functions with try statements) still look their own and outer bindings up by
  name; agent/bindings-lexical resolves those to slots.
- A global read is about 29 instructions on a record hit: two epoch loads
  (the runtime's is imported), the record, its value and the accessor test.
  A write of a writable global is about 140 with the box of its value.
- Global lexical (`let`/`const`/`class`) reads and writes take the runtime's
  call. The script's own top-level lexical names keep it directly
  (`WasmTranslator::global_lexical_names`); a lexical name another script
  declared pays the record check first (about 7 instructions per read and 21
  per write).
