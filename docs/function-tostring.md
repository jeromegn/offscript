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

Per function: a 12-byte descriptor in the module's data, and nothing else. The
closure creation sequence passes the descriptor's address in the flag word it
already stores (`Function.strict`, bits 4..31; bits 0..3 are strictness, the
derived-constructor mark and the intrinsic cache), so creating a closure does
no extra work and allocates nothing, and a `Function` object is not larger.
Only a larger `i32.const` operand (up to four more bytes of code per closure
site) is added.

Per script that has functions: one data entry holding a 16-byte header (the
script's 64-bit FNV-1a hash over its UTF-16 units, and its length in units)
followed by its descriptors `(start, end, distance back to the header)`, all
offsets in UTF-16 code units. The entry does not depend on where it is placed,
and identical scripts share one. It is one more entry in the module's name
table, like the Unicode tables the runtime already stores that way.

The compiler never copies source text into the module.

## Compile time

* `vendor/boa-parser` records, for every function and class, the span from its
  first token to its last (`Cursor::span_since`, which uses the end of the most
  recently consumed non-line-terminator token). It is kept in
  `FunctionBody::source_span()` for everything with a body (a method's span
  excludes `static`), and in `ClassDeclaration`/`ClassExpression`. The spans
  are metadata and never take part in AST equality (`SourceSpan`).
* `vendor/jawsm/src/function_source.rs` collects the spans of a script with a
  visitor, converts the parser's line/column positions to UTF-16 offsets
  (the lexer counts code points and ends lines at `\n`, `\r`, `\r\n`, U+2028 and
  U+2029), and adds the data entry. `translate_script_with_source` is the entry
  point; `translate_script` (no source) leaves functions native.
* A class constructor reports the class's range: `translate_class` passes it
  down as `source_override`, including for the implicit constructor.
* Which scripts keep their text is decided in `backend::translate_script`:
  every source except the runtime's own preludes (`is_runtime_source`, which
  must list any new prelude: a missing entry shows up as growth of the minimal
  program's output). `Runtime::compile` units, the REPL, the HTTP guest, the
  CLI and the Test262 executor all go through it.

## Run time

`Function_toString` reads the descriptor from the flag word, then asks the host
for the text through one import:

    (import "ferroscript:js" "script_source"
      (func (param i32 i32 i32 i32 i32 i32) (result i32)))
    ;; (hash_low, hash_high, script_length, start, destination, count)

The host copies `count` UTF-16 code units of script `(hash, length)` starting
at unit `start` to linear-memory address `destination` and returns `count`.
Any other result means "text unavailable", and `toString` falls back to a
NativeFunction string. The guest uses the scratch area at `free_memory_offset`
and asks for at most 8,192 units (16 KiB) at a time, so a large function costs
several calls; the string is built by `new_static_string` /
`convert_static_string_to_string` / `add_strings`, existing constructors, so
the string representation work in `agent/strings` does not touch it.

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

Measured with `scripts/perf-gate.py` against trunk `6fac1e7` (CPUs 24, 25, one
repetition, a host with load average about 20), output as compiled with no text
embedded:

| Program | Output bytes | Compile instructions | Run instructions |
| --- | ---: | ---: | ---: |
| minimal `print(1)` | 1,643,105 to 1,644,797 (+0.1%) | +0.2% | n/a |
| raytrace | +3,041 (+0.2%) | +0.6% | -0.4% |
| richards | +2,683 (+0.2%) | +0.6% | +1.1% |
| navier-stokes | +2,660 (+0.2%) | +0.5% | +0.1% |
| deltablue | +3,188 (+0.2%) | +0.7% | -1.0% |
| splay | +2,432 (+0.1%) | +0.5% | 0.0% |
| crypto | +3,998 (+0.2%) | +0.7% | 0.0% |

The fixed part (+1,692 bytes) is the host import and `Function_toString`; the
rest is 12 bytes per function plus a 16-byte header. Embedding crypto's 64,521
bytes of source would have added 3.4% (6.8% as UTF-16). The wall-clock scores
in that run were not usable (the same binary moved by tens of percent on the
loaded host); the instruction counts agree within 1.1%. Closure creation runs
the same instructions as before, so no run-time difference is expected, and
`Function` objects are not larger.

`toString` itself: a 507-character function takes about 5.8 microseconds per
call (one host call, one allocation), and a 140,701-character function about
2.4 ms (18 host calls and 17 concatenations).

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

* Each `toString` call on a source function allocates its string (4 bytes per
  unit while `String` is an `I32Array`) and calls the host once per 8,192 units.
  Nothing is cached in the guest. A large function printed repeatedly pays the
  copy each time; the string lane's one-byte strings will shrink it.
* A function larger than one chunk is concatenated chunk by chunk
  (`add_strings`), which is quadratic in the number of chunks; that is the 2.4 ms
  of the 140,701-character case above. It becomes linear once `agent/strings`
  lands, so that figure is expected to drop with no change here: only
  `add_strings` and `convert_static_string_to_string` handle the string
  representation. Functions of hundreds of kilobytes are unusual in any case.
* The registry keeps compiled text for the life of the process, up to its cap.
