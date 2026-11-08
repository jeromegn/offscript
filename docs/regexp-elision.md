# Leaving out the RegExp engine

The embedded `regress` engine (`docs/regexp-engine.md`) adds about 236 KB
to every compiled program and about 0.3 s of Wasmtime compilation to every
load. `src/feature_use.rs` decides at
compile time whether a program can possibly create or run a regular
expression; when it provably cannot, the engine is not linked. The analysis
is sound and deliberately conservative: when in doubt, the engine stays.

Programs that provably cannot reach it omit it: `print(1)` is 14% smaller,
and 62.5% of Test262 files need no engine.

## Where it runs

`backend::start_scripts_with_hook` parses every script, then analyzes the
program's own scripts: everything except `RUNTIME_SOURCES` (the preludes,
`prepend.js` and the trailing `__fsDrain();`). For Test262 that is the
harness (bootstrap and includes) and the test; a 32-case batch is analyzed
as a whole. The result is `WasmTranslator::may_use_regexp`, which stays
`true` on every path that does not run the analysis. The native TypeScript
paths start from an empty script and lower IR that has no regular
expressions, so they omit the engine.

`JavascriptOptions::regexp_engine` decides, in
`backend::finish_with_partition`:

| Value | Engine |
| --- | --- |
| `Auto` (default) | linked unless the analysis proved it unreachable |
| `Always` | linked |
| `Never` | not linked; creating a RegExp throws an internal error |

The CLI takes `--regexp-engine auto|always|never` for `compile` and `run`
(JavaScript-mode scripts linked whole). A runtime that script units link
against (`docs/runtime-split.md`) always carries the engine, because its
units are not known yet; so does the REPL, whose later cells share the first
cell's engine. So does any module that can compile source at run time
(a `$fs_dynamic_compiler` global or `fs_dynamic_compile` function, as
`agent/runtime-eval` installs): its dynamic source is unknown when it is
compiled, so `auto` links the engine and `never` is an error. An unlinked
module loses its `regex_engine::FUNCTION_PREFIX` exports (the placeholder
memory and the stubs), so `regex_engine::link` leaves it unchanged on every
path, including the allocation-counting and HTTP profiling paths that
re-encode WAT. Its engine stubs throw "RegExp engine not linked; this is a
Ferroscript bug" if a RegExp is created anyway, so unsoundness shows up as a
clear error rather than a trap on the empty placeholder memory.

The WAT starts with `;; RegExp engine: linked (Auto)` or `omitted`.
`FERROSCRIPT_REGEXP_REASONS=1` prints the reasons, with examples of the
property keys that could not be proven harmless:

```text
ferroscript: RegExp use: computed property read; keys: index
```

## What reaches the engine

Checked against the runtime that `agent/regexp` landed (`105b905`). The engine is entered only
through `fs_regex_compile_pattern`, which `fs_regexp_record` calls eagerly
and validated tier-zero literals call on their first match. Every match needs
the returned handle, kept in a `RegExpRecord`. Records are
created by exactly:

- a regex literal (`fs_regexp_literal_record`, or
  `fs_regexp_validated_literal_record` after frontend grammar validation);
- the `RegExp` constructor (`RegExp_constructor`), installed only as the
  global `RegExp` binding, also reachable as `/x/.constructor` and through
  `%RegExp.prototype%`;
- `RegExpCreate` (`fs_regexp_create`) from `String.prototype.match`,
  `matchAll` and `search` with an argument that has no
  `@@match`/`@@matchAll`/`@@search` method.

`RegExp.prototype.compile`, `exec`, `test` and the `@@` methods need a
RegExp, or `%RegExp.prototype%` itself (whose `@@split` and `@@matchAll`
construct one through the species constructor). `String.prototype.split`,
`replace` and `replaceAll` reach the engine only through a RegExp argument.
No other runtime or prelude code calls into the engine: Date parsing, the
other String methods and the HTTP preludes (`url.js` splits on strings) do
not. A test checks that no prelude names `RegExp`, `match`, `matchAll` or
`search` or contains a regex literal.

So a program needs one of those values, and it can only obtain them by
naming them, by a property key computed at run time, through reflection that
hands out properties by enumerated or dynamic name, through dynamic code, or
through runtime code that reads a property whose key the program chose.

## Triggers

The program "may use RegExp" when any of these appears in its scripts.

- **A regex literal.**
- **A trigger name** in any position: identifier (reference or binding),
  property name, object literal or class member name, destructuring key,
  string literal, template string (cooked and raw):
  - `RegExp`, `match`, `matchAll`, `search`;
  - `Proxy` (traps receive keys and receivers), `getOwnPropertyNames`,
    `ownKeys` (enumerate keys), `getOwnPropertyDescriptors` (hands out every
    value, enumerable or not), `__lookupGetter__`, `__lookupSetter__`;
  - `eval`, `Function`;
  - the runtime's internal objects, which user code can reach by name:
    `JAWSM`, `__es`, and every name starting with `__fs` (the preludes'
    global helpers), except `__fs_test262_html_dda`, the Test262
    executor's `[[IsHTMLDDA]]` function, which returns `null` or
    `undefined` and which the runner's bootstrap reads in every case (a test
    checks that the bootstrap needs no engine).
- **A property access whose key is not provably harmless** (below), read or
  written, including `super[k]`, `a?.[k]`, computed destructuring keys and
  the key arguments of `Reflect.get`, `Reflect.getOwnPropertyDescriptor`
  and `Object.getOwnPropertyDescriptor`. Computed keys of object literal and
  class members are not accesses: they define properties of a new object.
- **Key-reading reflection outside harmless shapes:**
  - `Reflect` other than as `Reflect.m`; `Reflect.get` and
    `Reflect.getOwnPropertyDescriptor` other than as direct calls with a
    harmless key (`Reflect.apply` and the others read no keys, so
    `Reflect.apply` may be passed on, as the Test262 bootstrap does);
  - `getOwnPropertyDescriptor` other than as a direct call with a harmless
    key;
  - `stringify` other than as a direct call whose second argument is absent,
    `null`, a function expression or an array literal of harmless constants.
    A property list makes `JSON.stringify` read any named property,
    enumerable or not, and call a `toJSON` hook on the value, so it hands out
    `String.prototype.match` to `Object.prototype.toJSON`. `JSON.stringify(x,
    undefined, 2)` is conservatively a trigger (`undefined` is an
    identifier).
- **Dynamic code:** `with`, `import()`, and a call of a property named
  `constructor` (`f.constructor(src)`, `new f.constructor(src)`,
  `f.constructor.call(...)`), the usual way to reach `Function`.

Everything else is harmless: other names, other reflection
(`Object.keys`, `values`, `entries`, `assign`, spread, `for-in`), getters,
`Symbol.match` overrides, `toString`/`valueOf` coercions, tagged templates
with harmless strings, `arguments[0]`, and spread arguments, because the
dangerous values are never enumerable (below) and every key that reaches a
property read is checked.

## Harmless keys

A key is harmless if its value cannot be the name of a dangerous property:
a trigger name, `Reflect`, `getOwnPropertyDescriptor`, `stringify` or
`constructor`, or a `__fs` name. Proven harmless:

- constants that are not such names, `typeof x`, and **non-string
  primitives**: numeric, BigInt, boolean and null literals, `void`, `!`,
  `delete`, unary `-`, `+`, `~`, `++`/`--`, every binary operator except
  `+` (which is a non-string primitive only when both operands are), `&&`,
  `||`, `??`, `?:` and `,` over such values, and assignments of them;
- **concatenations** that must start with a constant that no dangerous name
  starts with (`"on" + name`, `` `key:${k}` ``), or that start or end with a
  non-string primitive (`i + j * w`, `"" + i`): such a string ends or begins
  with a numeral, `NaN`, `Infinity`, `undefined`, `null`, `true` or
  `false`, and no dangerous name starts or ends with one (a test checks this
  against every prelude global);
- `a && b` when `b` is harmless, since a falsy `a` is harmless;
- **bindings that only ever hold non-string primitives**, so loop counters
  work: `for (var i = 0; i < a.length; i++) a[i]`.

Bindings are resolved lexically (function, block, loop, catch, class and
switch scopes; `var` hoisted; Annex B block functions also bind the
function's name). A binding holds non-string primitives unless its
declaration may store something else (parameters, functions, classes, catch
and `for-in`/`for-of` bindings, destructuring, `using`, `arguments`) or some
write does, including writes from closures (greatest fixpoint over
bindings). Undeclared names are global object properties, which any code can
change, so they are never harmless; neither are script-level `var`s, which
are global object properties too: `Object.assign(globalThis,
JSON.parse(text))` rewrites them without naming them. Script-level `let` and
`const` are declarative and immune.

## Runtime code the analysis relies on

The preludes are trusted, but they are callable from user code and read
global state at call time, so they must not read a property whose key the
program can choose. The audit found these paths, fixed in the first commit on
this branch (`tests/js/regexp-elision-runtime.js`):

- `__fsEach`, `__fsIterator`, `__fsSpeciesConstructor`,
  `Iterator.prototype.flatMap` (GetIteratorFlattenable) and URLSearchParams
  read `Symbol.iterator` and `Symbol.species` from the global `Symbol`
  binding. After `Object.assign(globalThis, JSON.parse('{"Symbol":
  {"iterator": "match"}}'))`, `new Set("abc")` called `"abc".match()`, and
  `promise.then` could construct the global `RegExp` as a species. They now
  use closure-level consts (script-level ones before the helpers left the global scope), which user code can neither replace nor shadow;
  that is also what the specification requires.
- `__fsCollectionMethods` read `constructor.prototype` once for the target
  and once for the value of each `defineProperty`, and was an enumerable
  global: `Object.values(globalThis)` reached it, and a getter could copy
  `String.prototype.match` onto a user object. It is now local to the
  prelude, with `__fsCollectionSpecies`.
- `JSON.parse` and `JSON.stringify` were enumerable (trunk fixed this
  independently); `Object.values(JSON)` would have reached the property-list
  reader without naming it.

The remaining assumptions, each checked when this was written:

- Built-ins are not enumerable, except the preludes' own globals (`print`,
  `Map`, `Set` and about 60 `__fs` helpers), and those are not gadgets: the
  only prelude reads with a caller-controlled key are the JSON property list
  (covered above) and the reads above. Enumeration (`Object.values`,
  `Object.entries`, `Object.assign`, spread, `for-in`) therefore never
  yields a dangerous value.
- No runtime code reads a key from replaceable global state. The other
  call-time `Symbol` reads (`prepend.js` reads `@@isConcatSpreadable` only
  as a boolean, and the `Iterator.prototype[@@toStringTag]` setter only
  writes) do not hand a value back.
- A module whose engine is omitted has no dynamic code. The `constructor`
  trigger covers direct calls only, and a program that stores
  `f.constructor` and calls it later reaches the Function constructor
  without a trigger; that is safe only while the module cannot compile
  source. `finish_with_partition` enforces this: a module with the dynamic
  compiler's global or entry function always links the engine
  (`dynamic_compilation_forces_the_engine`). Today only runtimes for script
  units can compile source (`agent/runtime-eval`), and they link the engine
  anyway; whole modules throw from `Function` and have no `eval`. If
  `agent/runtime-eval` renames its global or entry, it should use
  `backend::DYNAMIC_COMPILER_GLOBAL` and `DYNAMIC_COMPILE_FUNCTION`.
- `typeof globalThis` is `"undefined"` in Ferroscript today, which happens to
  stop `__fsSpeciesConstructor` from using `globalThis` as a constructor
  holder; the analysis does not rely on that.

## Measurements

Shared host, 2026-10-30, at `105b905` plus this branch.

| Selection | Files | Engine not needed |
| --- | ---: | ---: |
| Zoo workloads | 6 | 1 (splay) |
| Test262 stratified sample (`--sample-per-group 1`) | 221 parseable | 154 files (70%), 284 of 411 variants |
| Test262 core + Annex B, without modules | 43,101 parseable | 26,924 files (62.5%), 52,339 of 83,165 variants |

Unparsed files are syntax-error tests and files the parser rejects; they
never compile. In the full selection the most common reasons were (a file
can have several) computed reads and writes (about 9,900 and 9,600 files),
`Function` (5,800), `getOwnPropertyNames` and `getOwnPropertyDescriptor`
(4,900 each), regex literals (3,000), `Proxy` (2,000) and `eval` (1,700).
Computed keys are the only reason in 3,877 files (9%); computed writes alone
in about 1,080 (2.5%), which is what exempting plain writes would gain.

The Zoo workloads other than splay need the engine because of keys the
analysis cannot prove: deltablue `this.elms[index]` (a parameter), richards
`this.blocks[id]` and `[packet.id]`, navier-stokes `x[i + rowSize]` with
`rowSize` derived from a parameter, raytrace `for (var property in source)`,
crypto `this[i]` with parameter indices. Interprocedural or receiver-type
reasoning would be needed for those, and a parameter key is genuinely
attacker-controlled without it.

Output size and Wasmtime compilation (`Module::new` with the CLI's
configuration, which compiles on one thread; thread CPU time, median of 11
interleaved runs on a host running a full Test262 selection, so absolute
times are inflated):

| Program | `always` | `auto` | Compile CPU `always` | `auto` |
| --- | ---: | ---: | ---: | ---: |
| `print(1)` | 1,638,968 B | 1,402,763 B (-14.4%) | 3.32 s | 3.00 s |
| splay | 1,697,232 B | 1,461,027 B (-13.9%) | 3.68 s | 3.20 s |
| Test262 `Array/prototype/at/returns-item.js` with harness | 1,667,765 B | 1,431,560 B (-14.2%) | 3.32 s | 3.03 s |

The engine costs 236,205 bytes and about 0.3 s (0.25–0.32 s between the
fastest runs) of compilation per load, in line with
`docs/regexp-engine.md`. Elision helps loads without a compiled-code cache;
the Test262 executor's units always link it.

The analysis took 1.9 s for all 43,101 Test262 cases on the loaded host
(about 45 us each; 1.5 s when quieter) and 8.5 ms for the 221 sample
cases, against roughly 70 ms for compiling one case as a unit. It is one
walk over the program's own scripts plus a fixpoint over the bindings used
as keys.

## Soundness run

The full shipping-configuration selection (91,698 core and Annex B
variants), compiled as whole modules (`FERROSCRIPT_UNITS=0`, since units
always link the engine) in 32-case batches with `auto`, eight jobs, 33
minutes:

- No variant reported "RegExp engine not linked". 8,320 of the run's 12,109
  module compilations (69%) had no engine; a batch has none only if all of
  its cases need none.
- No variant that passes in `trunk-status.json` (`105b905`) stopped passing.
- 58 variants (29 files, such as `Array.prototype.every` over `Math`) pass
  but are recorded as failures; the trunk CLI passes them too, so the
  recorded statuses are stale. 2,934 Temporal variants recorded as
  `unsupported-compiler` (as units) fail at run time as whole modules.
  Neither is a pass, and omitting the engine cannot make a test pass, so a
  second run with `always` was not needed to attribute them.

## The same analysis decides the Unicode normalizer

`src/feature_use.rs` runs the analysis for a second feature, `Feature::Normalizer`
(docs/string-normalize.md). Its entry points are `normalize` and
`localeCompare` instead of `RegExp`, `match`, `matchAll`, `search` and
regular expression literals; the reflection, computed-key and dynamic-code
rules are shared, so a program that needs one engine only because of an
unprovable key needs both. `JavascriptOptions::normalizer`, `--normalizer`,
`FERROSCRIPT_NORMALIZER_REASONS` and the `;; Unicode normalizer:` WAT header
mirror the RegExp ones, and a runtime for script units, the REPL and any
module that can compile source at run time always link both engines.
