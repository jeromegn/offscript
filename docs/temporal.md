# Temporal

Lane: Temporal. Status: in progress (stages at the end).

Ferroscript implements the `Temporal` built-ins as the pinned Test262
(`d53ebc8`) expects them, with the ISO 8601 calendar only (this suite has no
`intl402`). Like the RegExp engine (docs/regexp-engine.md) and the Unicode
normalizer (docs/string-normalize.md), the date and time arithmetic is a
`no_std` Rust crate compiled to `wasm32-unknown-unknown` and statically linked
into the output; unlike them, Temporal also has a JavaScript layer and
natives that only programs that can reach Temporal carry, so every other
program compiles to the same bytes as before.

## Pieces

| Piece | Where | In which programs |
| --- | --- | --- |
| Engine: temporal_rs 0.2.6 behind a call interface | `crates/temporal`, built by `scripts/build-temporal.sh` into `src/temporal.wasm` | linked by `regex_engine::link` under `fs-temporal:` |
| JavaScript layer: constructors, prototypes, conversions, property bags, options | `src/temporal.js` | lowered as a prelude right after `prepend.js` (and the async driver) |
| Natives on `__es`, record type, placeholder memory, engine stubs, host imports | `src/temporal.rs` (`install`) | installed from `ecmascript::install` |
| Host time zones and clock (`ferroscript:temporal` imports) | `src/temporal.rs` (`link_host`), registered in `host::linker` | every host built on `host::linker`: `run`, the Test262 executor, the REPL |

The three program-side pieces are present together or not at all, decided
before lowering by `WasmTranslator::may_use_temporal`:

- whole modules: the feature analysis of the program's own scripts
  (`src/feature_use.rs`, `Feature::Temporal`, below);
- module bundles: the analysis of their modules;
- the separately compiled runtime that script units link against
  (docs/runtime-split.md): always, so units, `eval` and `Function` see
  Temporal, and units carry none of it. Its manifest and the unit baseline
  include the installer's data and functions like any other installer's.

`FERROSCRIPT_TEMPORAL_REASONS=1` prints why a program got Temporal, and the
WAT starts with `;; Temporal: linked` or `omitted`.

## The engine

temporal_rs is the Temporal implementation of Boa and Kiesel, adopted by
V8. With `default-features = false` it is `no_std`, has no system clock and
embeds no time zone data; it takes a `TimeZoneProvider` argument wherever
it needs zone data (the `*_with_provider` functions). It still pulls in
ICU4X `icu_calendar` with compiled data, which ISO-only use mostly leaves
to dead-code elimination (sizes below). The crate wraps it:

- **I/O area.** `fs_temporal_io()` returns 96 `f64` slots in the engine's
  memory: operands in `[0, 64)`, results in `[64, 96)`. Strings go to four
  text slots (`fs_temporal_text(slot, units)` reserves UTF-16 room the
  runtime fills). Results that are strings are UTF-16 in an output buffer
  (`fs_temporal_output`, `fs_temporal_output_length`). Buffers above 4 Ki
  units shrink again after a smaller use.
- **One entry point.** `fs_temporal_call(op, count)` runs operation `op`
  (`crates/temporal/ops.rs`; the numbers are mirrored by `OP_*` in
  `src/temporal.js`) and returns a code: -1/-2 a RangeError/TypeError whose
  message is the output text, 0 undefined, 1 a number, 2 the output text,
  3 a boolean, 4 null, 5+16n a Temporal object of n fields, 6+16n an array
  of n numbers.
- **Records.** A Temporal object's slots are numbers: its kind and fields.

  | Kind | Fields |
  | --- | --- |
  | 1 Instant | epoch milliseconds (floored), nanoseconds within them |
  | 2 Duration | years … nanoseconds (Numbers, as the specification stores them) |
  | 3 PlainDate | ISO year, month, day, calendar |
  | 4 PlainTime | hour … nanosecond |
  | 5 PlainDateTime | ISO year … nanosecond, calendar |
  | 6 PlainYearMonth | ISO year, month, reference day, calendar |
  | 7 PlainMonthDay | reference ISO year, month, day, calendar |
  | 8 ZonedDateTime | epoch milliseconds, nanoseconds, zone kind and two ids, calendar |

  Epoch nanoseconds (up to ±8.64 × 10²¹, 73 bits) are split so both parts
  are exact `f64`s. Each operation rebuilds temporal_rs values from the
  fields (cheap validated constructors) and writes its result back as
  fields; the engine keeps no per-object state, so nothing needs freeing
  when an object dies (Wasm GC has no finalizers).
- **Errors.** temporal_rs's error kinds map to RangeError (range, syntax,
  assertion) and TypeError; messages are its static strings.

## The runtime half

A Temporal object is an ordinary object whose value slot holds a
`$TemporalRecord { kind: i32, fields: (ref $TemporalFields), brand: i64 }`
(`$TemporalFields` is `[mut f64]`; the `i64` keeps the struct's shape
distinct from every other runtime type, since Wasm GC types are
structural). The prototype comes from `new.target` in constructors and from
a per-kind registry (`$fs_temporal_prototypes`) for engine results.

The natives (on the private `__es` object, captured by the prelude):

| Native | Meaning |
| --- | --- |
| `temporal_call(op, ...operands)` | marshal the operands (numbers as themselves, strings into text slots, Temporal objects as kind and fields, booleans as 0/1, anything else as NaN), call the engine, return its result or throw its error |
| `temporal_init(target, op, ...operands)` | the same, storing a Temporal result into `target` (a constructor's `this`) |
| `temporal_kind(value)`, `temporal_field(object, i)` | brand checks and slot reads |
| `temporal_register(kind, prototype)` | the prototype for engine results of `kind` |
| `temporal_builtin(function, name)` | a built-in method: no [[Construct]], no `prototype`, lazy `name` (so `get year` costs no property map) |
| `temporal_install(namespace)` | the global `Temporal` (writable, configurable, not enumerable) |

The JavaScript layer performs every step the specification lets a program
observe, in order: RequireInternalSlot, ToNumber/ToString/ToPrimitive and
the `ToIntegerWithTruncation` family, property bags (PrepareCalendarFields
reads fields in alphabetical order), and options (GetOptionsObject, then
each option in the order the specification lists them, which is mostly
alphabetical). It captures every intrinsic it uses when the prelude runs, so
later changes to globals or prototypes cannot change Temporal. It passes the
engine plain values: unit codes (0 auto, 1 nanosecond … 10 year), rounding
mode codes in the specification's table order, NaN for absent options.

## Time zones

UTC and its 17 IANA aliases (`Etc/UTC`, `GMT`, `Etc/GMT0`, …, all with
primary identifier `UTC`) and offset zones (`+05:30`) work everywhere,
without host data. Every other named zone is resolved by the host through
these imports, which the engine declares (`crates/temporal/zones.rs`) and
the linker resolves to the runtime's own imports of the same names, so a
linked module imports nothing new for them:

| Import (`ferroscript:temporal`) | Meaning |
| --- | --- |
| `tz_get(name, length) -> id` | the host's id of a zone named in any ASCII case, or -1 |
| `tz_name(id, out, capacity) -> length` | its case-normalized identifier (UTF-8) |
| `tz_primary(id) -> id` | the zone of its primary identifier (links resolved) |
| `tz_offset(id, epoch_seconds) -> seconds` | the UTC offset in effect |
| `tz_candidates(id, local_seconds, out) -> count` | the offsets of a wall-clock time: 1 or 2, or 0 in a gap with the offsets around it and the transition |
| `tz_transition(id, epoch_seconds, direction, out) -> found` | the next or previous transition that changes the offset |
| `now_ns() -> i64` | the current time |
| `system_time_zone(out, capacity) -> length` | the host's time zone identifier; empty for UTC |

Outputs are written to the engine's memory, which the runtime exports as
`ferroscript.temporal.memory`. Host ids are indices into a per-store table,
so records may hold them for the store's life. The engine implements
temporal_rs's `TimeZoneProvider` over these calls (transitions are whole
seconds, so it passes floored or ceiled seconds).

The CLI host (`src/temporal.rs`) reads the system's TZif files at run time,
from `$TZDIR`, `/etc/zoneinfo`, `/usr/share/zoneinfo`, `/usr/lib/zoneinfo` or
`/usr/share/lib/zoneinfo`, with [jiff](https://docs.rs/jiff) 0.2.38
(case-insensitive lookup, offsets, ambiguity, transitions; the `tzif` crate
would have needed all of that written again) and the `tzdata.zi` links for
primary identifiers. Instants outside jiff's ±9999 years fold into range:
before year -7537 every zone keeps its earliest offset, and after year 8307
the rules repeat every 400 Gregorian years. A host without data answers -1,
and named zones then throw a RangeError while UTC and offsets keep working.
A browser host supplies the same imports from its own data. No time zone
data is embedded in any module.

## Calendars

ISO 8601 only. Calendar identifiers are ASCII-case-insensitively checked to
be `iso8601`; any other calendar, including one in a string's `[u-ca=]`
annotation, is a RangeError. Each record keeps a calendar field (0 for
`iso8601`) so ICU4X calendars can be added with Intl without changing the
layout.

## Linking only where reachable

`Feature::Temporal` in `src/feature_use.rs` has the entry points `Temporal`
and `toTemporalInstant`, and keeps the shared triggers that enumerate names
or run unknown code (`getOwnPropertyNames`, `getOwnPropertyDescriptors`,
`ownKeys`, `Proxy`, `__lookupGetter__`, `__lookupSetter__`, `eval`,
`Function`, `with`, `import()`, calls of a `constructor` property, `__es`,
`__fs*`, `JAWSM`).

Unlike RegExp's, its analysis does not treat computed property keys or
key-reading reflection (`Reflect.get`, `getOwnPropertyDescriptor`,
`JSON.stringify` property lists) as triggers. RegExp's dangerous names are
properties of every string (`String.prototype.match`); Temporal's are
properties of the global object and `Date.prototype` only, under names no
other built-in uses, and are not enumerable. A program can reach them
without naming them only through a key it assembles at run time (for example
`globalThis['Tem' + 'poral']`) or through dynamic code (which is a trigger).
The RegExp rules would add Temporal to five of the six Zoo workloads (their
indices are parameters the analysis cannot prove harmless), against the
lane's requirement that programs that do not use Temporal stay
byte-identical. The cost of the exception is that such an assembled key sees
`undefined` in a whole module that never names Temporal; units (`run
--link runtime`, the Test262 executor) always carry Temporal. Treating
computed keys as triggers would restore full soundness at the price
measured below; that is the integrator's decision.

## Stages

1. Infrastructure, `Temporal.Instant`, `Temporal.Duration`.
