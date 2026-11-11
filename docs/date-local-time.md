# Date local time

`Date`'s local time is the host's time zone (ECMAScript's LocalTZA). The
runtime asks the host through memory-free `ferroscript:js` imports and caches
the answers; a host without zone data answers UTC.

## Host imports (`ferroscript:js`)

| Import | Meaning |
| --- | --- |
| `local_offset(time: f64) -> f64` | the local zone's UTC offset at the instant `time` (ms since the epoch), in ms |
| `local_period_start(time: f64) -> f64` | the instant where that offset began (ms), or -Infinity |
| `local_period_end(time: f64) -> f64` | the instant where it next changes (ms, exclusive), or +Infinity |
| `local_abbreviation(time: f64) -> i64` | the zone's abbreviation at `time` ("EDT", "+0530"): up to 7 ASCII bytes little-endian, the length in the top byte; 0 for none |
| `local_zone_push(code: f64) -> f64`, `local_zone_select() -> f64` | tests: assemble a zone name one character at a time, then make it the store's local zone (1 if found) |

The CLI host (src/temporal.rs) implements them with jiff over the same
system TZif data as Temporal's `ferroscript:temporal` imports. The local zone
is `TZ` or the system zone, read once per store (there is no notification of
a change at run time). `system_time_zone`, which Temporal.Now and Intl's
default zone read, now reports the same zone, so all three agree, including
after `local_zone_select`. A browser embedder supplies these four imports
(two more for tests) from its own zone data, with the same semantics; nothing
else is needed. A host without data returns 0, an unbounded period and 0,
which is UTC.

## The runtime

`fs_date_local_offset(t)` (vendor/jawsm/src/wasm.rs) keeps up to eight
offset periods `[start, end) -> offset`, filled round-robin: a getter on a
date within a cached period makes no host call; a miss makes three. The cache
holds 8 x 3 doubles and is emptied only by `local_zone_select`.
`fs_date_utc_from_local(local)` is UTC(t): it compares the offsets a day
either side; where they differ, a wall-clock time that occurs twice takes the
earlier instant, and one that a transition skips takes the offset before the
transition (so 02:30 on a spring-forward night becomes 03:30), as node does.

The getters (`getFullYear` ... `getUTCMilliseconds`, `getTime`, `valueOf`,
`getTimezoneOffset`) are built-ins (`fs_date_get`, installed as
`__es.date_method_*` with their names and lengths): the calendar field is
computed in Wasm, where it was a JavaScript function with fifteen
`Math.floor` calls.

## The paths

- Constructor with two or more arguments: the fields are local time.
- `Date.parse`: a date-time without an offset is local; date-only forms
  and forms with `Z` or an offset are UTC; the `toString` form parses its
  `GMT+hhmm` offset and ignores the parenthesized name.
- Local getters (`getFullYear` ... `getMilliseconds`, `getDay`, `getYear`)
  and setters (`setFullYear` ... `setMilliseconds`, `setYear`) work in local
  time; the UTC ones as before.
- `getTimezoneOffset`: whole minutes, truncated, as V8 reports offsets with
  seconds (local mean time).
- `toString`, `toTimeString`: `GMT-0400 (EDT)`. Node prints CLDR's long
  name in the parentheses (`Eastern Daylight Time`); there is no CLDR data
  here, so the zone's abbreviation is printed; the offset is the same.
  `toDateString`, `toLocaleString`, `toLocaleDateString`,
  `toLocaleTimeString` use local fields.
