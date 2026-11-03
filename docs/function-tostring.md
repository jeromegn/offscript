# Function.prototype.toString

Status: implemented. Lane `fn-tostring`.

`Function.prototype.toString` returns the exact source text of functions and
classes defined in source, and a NativeFunction string (`function name() {
[native code] }`) for built-ins, bound functions, callable proxies and the
runtime's own JavaScript. Functions, arrows, methods, accessors (object and
class, static or not, private or not), generators, async functions, async
generators and computed-name methods print the slice the specification defines:
from the first token (`async`, `*`, `get`, `set`, `function`, the name or the
parameter list) to the closing brace or last token of the body, never
including `static`. A class, with or without an explicit constructor, prints
the whole class text, `extends` clause included.

## Why the output carries no text

Embedding each script in its own output would roughly double it for ordinary
programs, and the host (the browser, the CLI that just compiled the file, the
Test262 executor) already holds that text. So a compiled module carries
only *where* each function is, and the host supplies the text the first time
it is needed.

Per function: a 16-byte descriptor in the module's data, and nothing else:
`(start, end, distance back to its script's header, arity)`, offsets in UTF-16
code units. The closure is created by `fs_function_with_site` instead of
`fs_function_with_strict` plus `fs_function_with_length`: it sets bit 4 of
`Function.strict` (bits 0..3 are strictness, the derived-constructor mark and
the intrinsic cache; bits 8..31 are the realm tag, `docs/realms.md`) and stores
the descriptor's address in `Function.source`. The arity moves into the
descriptor, which `fs_function_properties` reads when `length` is first
observed. So creating a closure costs the same one call it cost before,
allocates nothing, and a `Function` object is not larger: the field fits in
the copying collector's 8-byte alignment (a `Function` is 48 bytes either
way). Functions without source text keep their packed arity.

The address used to be a word address in bits 6..28 of `Function.builtin`,
the 23 bits that otherwise hold the arity, which put every descriptor below
32 MiB: once linear memory grew past that (64 MiB of ArrayBuffers, or about
60 iterations of Octane's CodeLoad), `new Function` and every eval with a
function in it failed with "Dynamic compilation of this source is not
supported" (docs/dynamic-unit-memory.md).

Per script that has functions: a 16-byte header, the script's 64-bit FNV-1a
hash over its UTF-16 units and its length in units, before its descriptors.
Identical scripts share one header, and descriptors are shared by equal
`(script, start, end, arity)`.

The compiler never copies source text into the module.

### Where the descriptors go

Last. Names, property keys and string literals are addressed by their data
offsets, and the runtime hashes those offsets: a property map's key filter
(`fs_property_key_bit`) and its 512-entry lookup cache are indexed by
`key ^ (key >> 9)`. Which hot property names collide, and so how many
instructions a lookup takes, depends on where each name lands. A first version
put each script's descriptors in the data as it translated the script, ahead of
every later literal, and moved the instruction count of two Zoo workloads by
+12% and +17% against the unchanged trunk (the third and fourth at +0.1% to
+0.4%), with the generated code otherwise the same. Anything that shifts the
runtime's own data literals does it too: replacing the one `data!` literal that
`Function.prototype.toString` used with two array literals gave raytrace +8%.

So the translator hands out a placeholder operand (the complement of a site
index) when it creates a function, collects the sites in a `SourceTable`, and
`jawsm::resolve_function_sources` places every descriptor after the module's
last name, string and table, then patches each `i32.const` placeholder before a
`call $fs_function_with_site`. `backend::finish_with_partition`, `finish_unit`
and the dynamic unit compiler call it where their data is final; a call it
cannot patch is an error, not a silent loss of source text. No other literal's
address changes: against trunk the Zoo workloads' instruction counts are within
the gate's budget (see Costs), and the descriptors are not in the name table.
`Function_toString` still returns the `data!` literal it has always returned for
a function with no usable name, in the place in the runtime's data it had.

## Compile time

* `vendor/boa-parser` records, for every function and class, the span from its
  first token to its last (`Cursor::span_since`, which uses the end of the most
  recently consumed non-line-terminator token). It is kept in
  `FunctionBody::source_span()` for everything with a body (a method's span
  excludes `static`), and in `ClassDeclaration`/`ClassExpression`. The spans
  are metadata and never take part in AST equality (`SourceSpan`).
* `vendor/jawsm/src/function_source.rs` converts the parser's line/column
  positions to UTF-16 offsets (the lexer counts code points and ends lines at
  `\n`, `\r`, `\r\n`, U+2028 and U+2029) as each function is translated, and
  records its site. `translate_script_with_source` is the entry point;
  `translate_script` (no source) leaves functions native.
* A class constructor reports the class's range: `translate_class` passes it
  down as `source_override`, including for the implicit constructor.
* Which scripts keep their text is decided in `backend::translate_script`:
  every source except the runtime's own preludes (`is_runtime_source`, which
  must list any new prelude: a missing entry shows up as growth of the minimal
  program's output). `Runtime::compile` units, the REPL, the HTTP guest, the
  CLI and the Test262 executor all go through it.

## Run time

`Function_toString` reads the descriptor's address from `builtin` (when bit 4 of
`strict` says it is there), then asks the host
for the text through one import:

    (import "ferroscript:js" "script_source"
      (func (param i32 i32 i32 i32 i32 i32) (result i32)))
    ;; (hash_low, hash_high, script_length, start, destination, count)

The host copies `count` UTF-16 code units of script `(hash, length)` starting
at unit `start` to linear-memory address `destination` and returns `count`.
Any other result means "text unavailable", and `toString` falls back to a
NativeFunction string. The guest uses the scratch area at `free_memory_offset`
and asks for at most 8,192 units (16 KiB) at a time, so a large function costs
several calls. Each chunk becomes a string with `fs_memory_utf16_string`
(one-byte when the units allow it, which source text nearly always does) and
the chunks are joined with `fs_string_concat` (`add_strings`), the string
representation's own helpers (docs/strings.md); the code never looks inside a
string except for the name check, which reads units with `fs_string_code`.

Every host that instantiates compiled modules must provide the import.
`host::linker` does, so the CLI, the Test262 executor, the REPL and the HTTP
server need nothing else. The browser host implements it from the source it
already caches, keyed by `(hash, length)` (`jawsm::script_identity`).

### The process registry (`src/script_sources.rs`)

For hosts that run what they compile, compiling registers the text of each
script that has functions, and the import answers from that registry. It is
shared by the process and bounded: 64 MiB of text (non-ASCII scripts also count
their UTF-16 copy, made on first fetch), evicting the least recently used
script. ASCII text is widened per fetch with no copy kept. Test262's batches of
32 cases hold about a megabyte.

A module compiled by one process and run by another has no registry entry. For
that, `--embed-source` (and `test262 compile`, whose output the runner runs in
another process) appends `ferroscript.sources`, a custom section of
`(hash, length, UTF-8 text)` records, to the module. It costs file size but no
instantiated memory, and `run`, `serve` and `test262 run` register it
(`script_sources::load_embedded`) before instantiating. Without the section,
and without a registry entry, source-defined functions print as native code.

The registry is not an isolation boundary: it is keyed by content hash, per
process.

## Dynamic functions and eval

`Function(...)`, `GeneratorFunction(...)`, `AsyncFunction(...)`,
`AsyncGeneratorFunction(...)`, indirect and direct eval, and dynamically loaded
modules compile their source as a unit in the running store
(`Runtime::compile_dynamic`). Every one of them goes through
`backend::translate_script_showing`, so the unit's text is registered when it is
compiled and its functions and classes print the slice they were written as:
`eval("(x => x + 1)")` gives `x => x + 1`.

CreateDynamicFunction is the one case where the text differs from what is
parsed. The unit is `(function (a,b\n) {\nbody\n})`, because the function must
not bind its own name, but the specification's source text is
`function anonymous(a,b\n) {\nbody\n}`. `jawsm::ShownSource` describes that:
the translator parses and positions against the compiled text, and registers
and describes the shown text, shifting every offset at or after the insertion
point (the name, nine units after `function `). Functions nested inside the
body, and in default parameter values, print from the shifted offsets. The
`anonymous` binding is absent, so `Function("return typeof anonymous")()` is
`"undefined"`.

A module's lowering (`module_units.rs`) keeps the function bodies of the module
it was given, and `export default class {}`, which it rebuilds with a name,
carries the class's range across.

Dynamic units run in the process that compiles them, so the registry always has
their text; `--embed-source` only matters for the program's own scripts.

## Costs

Measured with `scripts/perf-gate.py` against trunk `6e4a6f2` (CPUs 24, 25, one
repetition, a host with load average about 20), output as compiled with no text
embedded:

| Program | Output bytes | Compile instructions | Run instructions |
| --- | ---: | ---: | ---: |
| minimal `print(1)` | 882,681 to 883,831 (+0.1%) | +0.2% | n/a |
| raytrace | +2,552 (+0.2%) | +1.0% | -0.1% |
| richards | +2,207 (+0.2%) | +1.0% | +0.3% |
| navier-stokes | +2,180 (+0.2%) | +1.0% | 0.0% |
| deltablue | +2,748 (+0.2%) | +1.0% | 0.0% |
| splay | +1,938 (+0.2%) | +0.9% | +0.1% |
| crypto | +3,617 (+0.3%) | +1.1% | 0.0% |

The fixed part (about 1.15 KB) is the host import, `Function_toString` and
`fs_function_with_site`; the rest is 16 bytes per function plus a 16-byte
header per script. Embedding crypto's 64,521 bytes of source would have added
4.7% to its output (9.3% as UTF-16). The wall-clock scores of that run were
not usable (the same binary moves by tens of percent on the loaded host); the
instruction counts agree within 0.3%. Closure creation makes the same one call
as before, so no run-time difference is expected, and `Function` objects are
not larger. The compile cost is the parser's span bookkeeping, one position
conversion and hash per script, and one walk over the functions the script
added, to patch the placeholders.

The first version of this change added the descriptors to the data as it
translated each script, and measured +12% (raytrace) and +17% (richards) run
instructions against trunk with the same generated code, only because every
later literal's address had moved ("Where the descriptors go"). With them last,
both are within 0.3%.

`toString` itself, with the one-byte string representation: a 507-character
function takes about 3.2 microseconds per call (one host call, one
allocation), and a 140,701-character function about 0.95 ms (18 host calls
and 17 appends that share one growing array). With the two-byte
`I32Array` strings they were 5.8 microseconds and 2.4 ms, the latter
quadratic in the number of chunks.

Test262: `built-ins/Function/prototype/toString` 128 to 152 of 160 variants with
the base this was first measured on, and 160 of 160 once the dynamic `Function`,
`AsyncFunction`, `GeneratorFunction` and `AsyncGeneratorFunction` constructors
exist (checked with exact comparisons, not only the NativeFunction fallback). The
Test262 helper `assertToStringOrNativeFunction` accepts a NativeFunction string
where source is expected, so those tests also passed before; with the helper
replaced by an exact comparison, all 55 tests that use it pass, the 4 dynamic
constructors included. 25,587 variants across `built-ins/Function`
and the function, class, generator, async, object and arrow directories of
`language/` have no regression against the recorded trunk statuses. The
stratified sample (559 variants) matches trunk exactly.

### Remaining costs

* Each `toString` call on a source function allocates its string (one byte per
  unit for ordinary source) and calls the host once per 8,192 units. Nothing is
  cached in the guest, so a large function printed repeatedly pays the copy
  each time.
* A function larger than one chunk costs one host call and one intermediate
  string per chunk; the joins are amortized linear (appends into a growing
  owner array), so the cost is proportional to the function's size.
* The registry keeps compiled text for the life of the process, up to its cap.
