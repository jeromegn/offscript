# Intl (ECMA-402): measured design

First-use compilation and native package measurements are in [intl-cold.md](intl-cold.md).

Current constructor status (the design history below predates implementation):

| API | Support |
| --- | --- |
| NumberFormat, PluralRules, DateTimeFormat, Collator, ListFormat, RelativeTimeFormat | Implemented; number styles and limitations in [intl-number-styles.md](intl-number-styles.md). |
| Locale | Implemented, lazy constructor; information APIs and specification-version differences in [intl-parts.md](intl-parts.md). |
| supportedValuesOf | All six keys; constructor-consistent catalogues in [intl-parts.md](intl-parts.md). |
| DisplayNames | All six types, widths, fallback and languageDisplay; see [intl-parts.md](intl-parts.md). |
| Segmenter | All three granularities and Segments APIs; dictionaries optional. See [intl-parts.md](intl-parts.md). |
| DurationFormat | All styles, per-unit options, fractional digits, format and parts; remaining symbol-data limits in [intl-parts.md](intl-parts.md). |

Status: design and measurements only. No Intl API is implemented, and no
runtime behavior changed. Lane intl-design. The measurement code is in
`bench/intl/`, and the results it writes are in `bench/intl/results/`.

## Summary

The working recommendation holds, with four changes. It was: ICU4X 2.3 for
the code, linked per component only into programs that can reach it, with
locale data that the host provides and that is loaded lazily.

1. **Host-provided data works and costs little.** A prototype engine asks
   the host for one postcard payload per (marker, locale) through two
   imports. It formats numbers in ten locales, fallback included, exactly as
   the same engine does with ICU4X compiled data linked in. A request costs
   about 0.27 us, and the guest's memory stays at 3 pages. An operation
   needs few, small payloads. `NumberFormat` makes 2 requests (24-40 B).
   `DateTimeFormat` with a date and a time makes 8-9 requests (175-370 B).
   Only time zone names are large: 18-31 KB per locale for
   `timeZoneName: "long"`.
2. **Use one prebuilt engine, pruned at link time, not one module per
   component.** Pruning the all-components engine to the exports a program
   reaches keeps 42-49 KB of code for `NumberFormat` or `PluralRules` alone
   and 151 KB for `DateTimeFormat`. That is within 1.5-13 KB of building
   each component separately, and the components then share the 25 KB base
   (allocator, locale parsing, glue) and one memory. Separate modules would
   each repeat that base, and `DateTimeFormat` already contains
   `NumberFormat`.
3. **The engine should live in the shared runtime (R), not in each
   program.** The reachability analysis cannot prove the computed keys in 5
   of the 6 Zoo workloads (docs/regexp-elision.md), so they would link the
   whole engine: 206 KB for the 2.3 components, or 11% of a 1.9 MB program.
   Linked units, which `run` and the browser use, carry no engine code: R
   carries it once per host, and Wasmtime compiles it once (about 0.2 s,
   then cached). Whole modules (`compile`) use the analysis, with new entry
   points per component (below).
4. **Move locale services to the host.** The host already knows which
   locales it has, so it should canonicalize locale lists, negotiate
   locales (ResolveLocale) and answer `Intl.Locale` queries. In the guest
   they would cost 43 KB of code and 87 KB of alias and likely-subtag data,
   and every Intl constructor needs them.

Per-program cost for whole modules (module bytes without names, with the
data the host sends at run time):

| Program | Engine code linked | Data at run time |
| --- | ---: | --- |
| No Intl | 0 | none |
| `(1234.5).toLocaleString("en-US")` only | 46 KB (decimal), or 144 KB if the receiver is not provably a primitive (below) | 2 requests, 38 B of postcard |
| `DateTimeFormat` in two locales, date and time | 144 KB (172 KB with `timeZoneName`) | 2 × (8-9 requests, 175-370 B); with long zone names 2 × 18-31 KB |
| Linked unit (`run`, browser), any of the above | 0 (in R, once per host) | the same |

Host binary growth (x86-64, measured): carrying the number, plural, date,
calendar and time zone data the formatters above load adds 0.97 MB for 47
common locale tags and 4.2 MB for all of ICU4X's locales (about 340). Time
zone names are about half of it. Word segmentation dictionaries would add
another 3.07 MB. A browser whose text layout links ICU4X's segmenter
(Blitz/Parley do) already carries those dictionaries.

When this was measured, icu_collator, icu_list, icu_experimental,
icu_casemap and 2.3 releases of icu_segmenter and icu_locale were missing
from the offline cache. They have since been fetched ("Fetched crates").

## How it was measured

`bench/intl/probe` is a `no_std` cdylib for `wasm32-unknown-unknown`, built
like `crates/normalizer`: dlmalloc, `panic = "abort"`, `opt-level = "z"`,
LTO, one codegen unit. Each Cargo feature adds one exported entry point that
uses a component the way an ECMA-402 built-in would, so LTO keeps what a
runtime would need:

| Feature | What the entry point does |
| --- | --- |
| (base) | parse and write a BCP-47 tag (`icu_locale_core`), I/O buffers, allocator |
| `decimal` | `DecimalFormatter` with default options, formatting a decimal string |
| `plurals` | `PluralRules` cardinal or ordinal, `category_for` |
| `datetime_gregorian` | `FixedCalendarDateTimeFormatter<Gregorian, YMD>` (field set fixed at compile time) |
| `datetime` | `DateTimeFormatter` with a field set built at run time (`FieldSetBuilder`) and the calendar from the locale: the shape of `Intl.DateTimeFormat` |
| `datetime_zoned` | the same with `timeZoneName` (any zone style) and an IANA zone |
| `calendar` | `AnyCalendar` conversion from ISO, for all 16 calendars (Temporal) |
| `time` | `IanaParserExtended`: canonical IANA id and BCP-47 zone id |
| `segmenter_*` | grapheme, word (dictionaries, or `auto` with LSTM) and sentence segmentation of UTF-16 |
| `locale` | `LocaleCanonicalizer` (extended) and `LocaleExpander::maximize` |
| `normalizer` | NFC through `icu_normalizer`, only to measure overlap |

Data modes: `buffer` links no locale data. Every constructor goes through
`try_new_with_buffer_provider` with the host provider
(`probe/src/provider.rs`); with the `unstable_ctors` feature, DateTimeFormat
uses `try_new_unstable` over `as_deserializing()` instead (below). `baked` links ICU4X's compiled data, either for
all locales or for a subset. `bench/intl/tools` has three tools:

- `subset-data` writes an `ICU4X_DATA_DIR` that keeps only the chosen
  locales. Each marker's trie is rebuilt and only the values it reaches
  stay. The `icu_*_data` crates read that directory instead of their own
  data. It also reports each marker's bytes per locale and per identifier.
- `wasm-sizes` splits a module into sections, code bytes and data bytes,
  and attributes function bodies to crates by their demangled names.
- `wasm-reach` computes the code reachable from a set of exports.

`bench/intl/measure.py` builds every configuration and writes
`results/sizes.json` and `results/data-*.json`.

Cargo admits only one semver-compatible version of a crate per graph. The
offline icu_segmenter 2.4 requires icu_collections and icu_locale_fallback
`~2.4`, and icu_locale 2.2 requires icu_collections `~2.2`, so neither can
share a graph with the 2.3 components. They are measured from their own
manifests (`probe-segmenter`, `probe-locale`) over the same source. All three
graphs resolve the shared crates exactly as `crates/normalizer/Cargo.lock`
does (icu_provider 2.4.0, icu_locale_core 2.4.0, zerovec 0.11.9, yoke
0.8.4), plus postcard 1.1.3 for the host-data path.

```sh
bench/intl/cargo.sh build --offline --locked --release \
    --manifest-path bench/intl/tools/Cargo.toml --target-dir target/intl-tools
python3 -I bench/intl/measure.py            # about 16 minutes, 85 builds
python3 -I bench/intl/measure.py --reports-only
bench/intl/cargo.sh build --offline --locked --release \
    --manifest-path bench/intl/host/Cargo.toml --target-dir target/intl-host
target/intl-host/release/ferroscript-intl-host \
    target/intl-measure/wasm/decimal.buffer.wasm target/intl-measure/wasm/decimal.baked.wasm
target/intl-host/release/request-log target/intl-measure/keys-2.3.json
# The 64 KiB-stack runs: build the probe with this, then pass it to
# ferroscript-intl-host (decimal) or ferroscript-intl-host --datetime.
CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS="-C link-arg=-zstack-size=65536" \
    bench/intl/cargo.sh build --offline --locked --release --target wasm32-unknown-unknown \
    --manifest-path bench/intl/probe/Cargo.toml --target-dir target/intl-bench-stack64 \
    --features baked,datetime
```

`bench/intl/cargo.sh` takes a build slot and a memory-limited scope like
`scripts/agent-cargo.sh`, off the perf gate's CPUs. Sizes are deterministic.
Times come from a shared, loaded host (Ryzen 9 7950X): use the ratios, not
the absolute values.

## Code size per component

Bytes are module sizes without the name section (what ships stripped).
"Deser." counts serde, postcard and the `Deserialize` impls of data structs.
Data with host-provided data is constant tables only.

| Component | Host data: module | code | data | deser. | Compiled data, all locales: module | data |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| base | 25,047 | 24,103 | 508 | 0 | | |
| decimal (NumberFormat core) | 45,793 | 43,909 | 1,106 | 761 | 58,964 | 10,098 |
| plurals (PluralRules) | 42,234 | 40,584 | 933 | 1,503 | 57,552 | 13,169 |
| decimal + plurals | 54,219 | 51,829 | 1,510 | 2,115 | | |
| datetime, Gregorian YMD fixed | 86,867 | 83,702 | 2,160 | 1,127 | 283,752 | 204,516 |
| datetime (DateTimeFormat shape) | 143,977 | 137,644 | 5,048 | 3,765 | 813,040 | 676,716 |
| datetime with time zone names | 172,226 | 165,616 | 5,184 | 7,934 | 3,831,086 | 3,678,572 |
| calendar (all 16, Temporal) | 44,695 | 40,968 | 2,936 | 285 | 39,182 | 2,892 |
| time (IANA ids) | 36,539 | 35,063 | 846 | 185 | 48,164 | 20,045 |
| all 2.3 components | 205,540 | 197,796 | 5,908 | 9,313 | 3,877,224 | 3,696,024 |
| segmenter, grapheme (2.4) | 33,369 | 32,184 | 547 | 1,035 | 38,030 | 10,912 |
| segmenter, sentence (2.4) | 33,415 | 32,230 | 547 | 1,035 | 42,382 | 15,264 |
| segmenter, word with dictionaries (2.4) | 59,441 | 54,448 | 4,200 | 4,627 | 3,111,404 | 3,070,894 |
| segmenter, word with LSTM (2.4) | 74,847 | 69,737 | 4,197 | 4,162 | 2,396,475 | 2,344,922 |
| segmenter, all three (2.4) | 61,534 | 56,472 | 4,200 | 4,627 | 3,126,907 | 3,085,650 |
| locale canonicalize + maximize (2.2) | 68,471 | 66,315 | 1,256 | 5,512 | 128,477 | 86,921 |

- **The base is 25 KB and every component pays it once per module.** It is
  dlmalloc (5.4 KB), icu_locale_core with tinystr and litemap (8 KB), and
  core, alloc and compiler builtins (3 KB). The rest is the probe's
  buffers and entry points. The buffer-provider path adds about 9 KB on top
  (icu_provider, postcard, zerovec, fixed_decimal). That is what `decimal`
  and `plurals` share: their sum minus their union is 33.8 KB.
- **Deserialization is cheap: 9.3 KB for all 2.3 components.** ICU4X data
  structs are zero-copy (`VarZeroCow`, `ZeroVec`, `ZeroTrie`), so
  deserializing validates bytes and borrows them. With host data, decimal
  code is even smaller than with compiled data (43.9 KB against 48.1 KB),
  because the fallback algorithm and its data move to the host.
- **Use the version-pinned `_unstable` constructors for DateTimeFormat.**
  `DateTimeFormatter::try_new_with_buffer_provider` wraps the provider in a
  compatibility layer that converts 2.0-era time zone data at run time:
  `metazone_timezone_compat` and a ZeroTrie builder, about 29 KB.
  `try_new_unstable(&provider.as_deserializing(), ...)` skips it. The table
  uses that form, as the probe does with the `unstable_ctors` feature;
  `results/sizes.json` also has the `with_buffer_provider` rows (201,467
  and 146,022 bytes). The `_unstable` constructors are tied to the exact
  ICU4X version, which the engine pins anyway.
- **Compiled data is mostly date patterns, time zone names and segmenter
  dictionaries.** Number and plural data for all locales is 10-13 KB, and
  6 KB of that is the fallback algorithm's own data (likely subtags,
  parents).
- **Calendars need almost no data.** `calendar` is 20 KB above the base and
  links 2.9 KB of tables. Those are packed year tables compiled into
  icu_calendar for the Chinese and Korean calendars (from 1912, 1900 for
  Qing) and Hijri Umm al-Qura, with arithmetic approximations outside their
  range. The other calendars are arithmetic, and the Japanese eras are a
  singleton built in code.

Wasmtime compile time (`Module::new`, one thread, loaded host, modules with
names): base 28 ms, decimal 50 ms, plurals 35 ms, datetime 102 ms, datetime
with zones 157 ms, all 2.3 components 195 ms, segmenter 66 ms, locale 75 ms.
For comparison, `src/normalizer.wasm` takes 25 ms and
`src/regex_engine.wasm` 162 ms.

### One engine, pruned per program

`wasm-reach` over the all-components engine (`all_2_3_unstable`, 197,796
bytes of code) follows direct calls and `ref.func` from the exports a
program would use. Once any reachable function makes an indirect call, it
also keeps every function in an element segment. That table holds only 9
functions (1,142 bytes), so the bound is tight.

| Exports kept | Reachable code | Same component built alone |
| --- | ---: | ---: |
| base only | 24,397 | 24,103 |
| decimal | 49,371 | 43,909 |
| plurals | 42,060 | 40,584 |
| decimal + plurals | 53,550 | 51,829 |
| datetime | 150,987 | 137,644 |
| datetime with zones | 174,688 | 165,616 |
| calendar | 46,937 | 40,968 |
| time | 37,836 | 35,063 |
| all | 197,796 | |
| segmenter grapheme / sentence / word (from all three: 56,472) | 48,871 / 48,484 / 55,100 | 32,184 / 32,230 / 54,448 |

Pruning gets within 1.5-13 KB of a separate build. The gap comes from LTO
inlining decisions made for the larger engine. Segmentation is the
exception: the three granularities share one generic rule iterator, so
each keeps about 48 KB. Pruning fits the existing linker:
`regex_engine::link` already re-encodes the engine's code with new
indices, so dropping unreachable bodies means changing that index map,
roughly a hundred lines. Data segments are not pruned, but with
host-provided data the engine's data is 6 KB.

### Overlap with the normalizer

`src/normalizer.wasm` is 22,256 bytes of code: dlmalloc 5,361, core 4,242,
icu_normalizer 3,943, its wrapper 2,724, icu_collections 2,302, smallvec
1,190, alloc 954 and compiler builtins 702 (rebuilt with names). An Intl
engine would share only dlmalloc, the builtins, smallvec and part of core
and alloc, about 8-10 KB. icu_collections is used only by the segmenter
(2.4) and icu_locale (2.2), which are different versions offline. Merging
the normalizer into the Intl engine therefore saves about 9 KB, and only in
programs that use both. In the probe, merging decimal and NFC saved 26 KB,
but most of that was the probe's own locale parsing, which the real
normalizer does not have. The normalizer's 100 KB of baked data cannot be
pruned per program. **Keep the normalizer separate.** Both share one
version family: the same icu_provider, icu_locale_core and zerovec
versions.

## Data per locale and per component

### Compiled into the guest

These are data-segment bytes of `baked` builds with `ICU4X_DATA_DIR`
subsets. The `und` column includes the root locale and the fallback
algorithm's data. Each `+` column is the increase over the column before
it, the `ar` and `ru` columns are increases over und plus en, and the last
two columns are totals:

| Component | und | + en | + ja | + pl | ar (over en) | ru (over en) | 47 tags | all |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| decimal | 7,398 | 0 | 0 | 36 | 80 | 36 | 8,070 | 10,098 |
| plurals | 5,869 | 308 | 0 | 220 | 148 | 252 | 8,705 | 13,169 |
| datetime, Gregorian YMD | 9,220 | 1,296 | 896 | 1,424 | 1,320 | 1,872 | 55,660 | 204,516 |
| datetime (all field sets, all calendars) | 15,748 | 4,240 | 7,488 | 4,312 | 5,088 | 7,064 | 216,916 | 676,716 |
| datetime with time zone names | 47,548 | 8,544 | 23,904 | 15,888 | 24,440 | 26,616 | 832,316 | 3,678,572 |

Several cells are 0 because ICU4X's data removes entries equal to their
parent: `en` number symbols are the root's. Segmenter data does not depend
on the locale. Word segmentation needs the Chinese and Japanese dictionary
(2.0 MB) and the Thai, Lao, Khmer and Burmese dictionaries (1.0 MB), or
LSTM models for those four (0.31 MB). Which one is needed depends on the
*text*, not on the locale.

### Sent by the host

`host/src/bin/request-log.rs` constructs each formatter against ICU4X's
compiled data through a provider that logs every request. It puts all 2.3
components behind one `AllBaked`, with fallback done as the host would do
it. It then looks up the bytes of the identifier that answered each
request. These are the payloads a host sends. Sizes are zero-copy bytes;
postcard adds a few bytes of length prefixes per payload (decimal: 18 B
encoded for 14 B of symbols). Each cell is requests / bytes
(`results/requests.json`):

| Operation | en-US | ja-JP | pl-PL | ar-EG | ru-RU | th-TH |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| NumberFormat | 2 / 24 | 2 / 24 | 2 / 25 | 2 / 40 | 2 / 25 | 2 / 24 |
| PluralRules cardinal | 1 / 30 | 1 / 0 | 1 / 180 | 1 / 75 | 1 / 180 | 1 / 0 |
| DateTimeFormat Gregorian YMD, fixed | 5 / 248 | 5 / 127 | 5 / 226 | 5 / 189 | 5 / 323 | 5 / 312 |
| DateTimeFormat date + time (medium) | 9 / 338 | 8 / 175 | 8 / 274 | 9 / 263 | 8 / 371 | 8 / 352 |
| DateTimeFormat full date with weekday | 7 / 413 | 7 / 228 | 7 / 401 | 7 / 491 | 7 / 552 | 7 / 729 |
| + `timeZoneName: "short"` | 12 / 7,246 | 11 / 6,981 | 11 / 7,111 | 12 / 7,073 | 11 / 7,163 | 11 / 7,144 |
| + `timeZoneName: "long"` | 15 / 18,210 | 14 / 21,004 | 14 / 23,383 | 15 / 23,367 | 14 / 24,233 | 14 / 30,739 |

- **A date-and-time formatter loads 8-9 payloads.** They are the calendar
  preference, the glue pattern, the date pattern for the requested field
  set and length, the time pattern, month, year and day-period names, and
  number symbols and digits. `th-TH` gets the Buddhist calendar's data and
  `ja-JP-u-ca-japanese` the Japanese era names.
- **Time zone names are the only large payloads.** `timeZoneName: "short"`
  adds `TimezonePeriodsV1` (6,762 B, the same for every locale, loaded
  once). `"long"` adds the location names of every zone for the locale
  (8-16 KB), the specific names (2-6 KB) and the standard names (0.8-1.9
  KB).
- **Locale-independent requests:** `IanaParser` loads 9,511 B of IANA ids
  once. Of the calendars, only the Japanese loads anything (its era table).

So "lazily per component and per locale" can be finer than that: per
(marker, field set, length, locale). That granularity is what keeps
payloads this small.

### Carried by the host

Measured with the `request-log` binary built against `ICU4X_DATA_DIR`
subsets. That binary links number symbols and digits, plural rules, every
calendar's date and time patterns and names, every time zone name style,
calendar data and the IANA parser: everything the formatters above can
load.

| Data in the x86-64 binary | Bytes | Increase |
| --- | ---: | ---: |
| root (`und`) only | 1,020,912 | |
| 47 tags (`REASONABLE` in measure.py: und; en with 001, GB, AU, CA, IN; es with 419, MX; fr with CA; de, it; pt with PT; nl, sv, da, nb, fi, pl, cs, sk, hu, ro, ru, uk, bg, hr, sr, el, tr, he, ar, fa, hi, bn, th, vi, id, ms, ja, ko; zh with Hant, Hant-HK) | 1,987,432 | +966,520 |
| every locale (about 340) | 5,233,120 | +4,212,208 |

Locale canonicalization data (aliases, likely subtags, parents, script
direction) adds 87 KB for every locale. Segmenter rules for the three
granularities add about 42 KB. Dictionaries add 3.07 MB, or 2.3 MB with
LSTM models plus the CJ dictionary. Per-marker and per-locale byte counts for every locale are in
`results/data-*-all.json`.

- **About half the per-locale cost is time zone names.** Before
  deduplication the 47 tags' data is 1.39 MB of zero-copy bytes, of which
  time zone names are 632 KB and date patterns and names 741 KB.
- **Deduplication shrinks this.** A blob generated with deduplication
  (below) shares identical values across calendars (the Gregorian,
  Buddhist, Japanese and ROC month names are identical), as LLVM already
  does for the baked statics: linked data is about 70% of the summed
  literal bytes.

## Host-provided data: prototype

### Interface

The engine imports two functions from `ferroscript:intl`:

| Import | Meaning |
| --- | --- |
| `data_len(marker, id, id_len, flags) -> i32` | find the payload for marker `marker` (ICU4X's 32-bit `DataMarkerIdHash`) and identifier `id` (`locale`, then `\x1E` and the marker attributes if any) after locale fallback; returns its length, -1 if the host has no such marker, -2 if no locale in the fallback chain has it. `flags` bit 0 asks for a prefix match of the attributes. |
| `data_read(dst)` | copy the payload found by the last `data_len` to `dst` in the engine's memory |

The guest side (`probe/src/provider.rs`) works as follows:

- It implements `DynamicDataProvider<BufferMarker>`. ICU4X's own
  `try_new_with_buffer_provider` or `_unstable` constructors over
  `as_deserializing()` turn the payloads into data structs that borrow from
  the buffer.
- The payload is copied once into an exact-size `Box<[u8]>` that the
  structs borrow (`DataPayload::from_owned_buffer`). There is no other
  copy.
- Payloads are cached by request, bounded by 32 entries and 256 KiB. An
  evicted payload stays alive only while a formatter holds it, through
  ICU4X's reference-counted cart.

The host (`host/src/main.rs`) answers from the compiled data linked into the
native binary, including ICU4X's locale fallback. The guest therefore links
neither the fallback code nor its 6 KB of data. Each (marker, identifier) is
encoded once and kept. ICU4X derives `Serialize` only with its `datagen`
feature, whose `databake` dependency is not in the offline cache, so the prototype encodes
the two markers `DecimalFormatter` loads by hand: a zero-copy field is its
bytes with a varint length.

### Results

The probe was built with `buffer,decimal`, and with `baked,decimal` for
comparison. Times are from three runs, each the best of five inner loops,
of the default build. The memory row is from the same builds linked with a
64 KiB stack (`-zstack-size=65536`, as for the normalizer):

| | Host data | Compiled data in guest |
| --- | ---: | ---: |
| Module (stripped) | 45,793 B | 58,964 B |
| Wasmtime compile (module with names) | 36 ms | 39-54 ms |
| Instantiation | 47-55 us | 56-70 us |
| Format with a cached formatter | 323-358 ns | 327-346 ns |
| New formatter, payloads cached | 1,002-1,019 ns | 1,077-1,081 ns |
| New formatter, no cached payload (2 requests) | 1,542-1,589 ns | |
| Host `data_len` / `data_read` per request | 90-93 / 60-62 ns | |
| Host's first encoding of a payload | 360-660 ns | |
| Guest memory with a 64 KiB stack: start / after 10 locales / after 120 formats in 40 locales | 128 / 192 / 192 KiB | 128 / 192 KiB |

Outputs are identical in both modes. For `-1234567.891`:

| Locale | Output |
| --- | --- |
| `en-US`, `ja`, `xx` (root) | `-1,234,567.891` |
| `de` | `-1.234.567,891` |
| `fr` | `-1 234 567,891` (narrow no-break space) |
| `pl` | `-1 234 567,891` |
| `ar` | `‎-1,234,567.891` |
| `ar-EG` | `؜-١٬٢٣٤٬٥٦٧٫٨٩١` |
| `hi-IN` | `-12,34,567.891` |
| `en-u-nu-thai` | `-๑,๒๓๔,๕๖๗.๘๙๑` |

`en-u-nu-thai` first asks for Thai symbols, which the host does not have
(`-2`). The formatter then falls back to `en` symbols with Thai digits, as
ICU4X does with compiled data.

- **A request costs about 270 ns.** The cold path minus the warm one is
  550 ns for two requests. That covers two host calls, the host's hash
  lookup (it allocates its key, which a production host would not), the
  copy, the guest's allocation and the cache insert. Deserialization is
  in the warm path.
- **Constructing from cached payloads is slightly faster than compiled
  data.** Compiled data walks the fallback chain inside the guest.
- **Memory:** after formatting in about 50 locale tags, the host holds 51
  distinct payloads totalling 1,043 bytes. The probe's default 1 MiB Rust
  stack makes the guest's memory 17 pages; a 64 KiB stack makes it 2.
- **DateTimeFormat in Wasm fits a 64 KiB stack.** It was run with compiled
  data in the guest (`intl-host --datetime`, `results/datetime-wasm.json`;
  the host's hand-written encoders cover only the decimal markers). A new
  formatter plus one format of a medium date and time takes 8.1-8.7 us per
  call in `ja-JP`. Outputs: `Oct 30, 2025, 2:05 PM` (en-US), `30.10.2025, 14:05`
  (de-DE), `30 paź 2025, 14:05` (pl-PL), `30 ต.ค. 2568 14:05` (th-TH,
  Buddhist), `令和7年10月30日 14:05` (ja-JP-u-ca-japanese).

### Production data pipeline

Serving slices of a blob, instead of encoding from compiled data, removes
the per-payload encoding and the hand-written encoders. Options:

- **Blob (recommended).** At host build time, `icu4x-datagen` (or
  `icu_provider_export` as a library) writes a postcard blob for the
  chosen markers and locales, with deduplication (`--format blob`). The
  host loads it with `icu_provider_blob::BlobDataProvider`, adds
  `icu_provider_adapters`' `LocaleFallbackProvider`, and copies each
  `DataResponse<BufferMarker>`'s bytes into the guest. The CLI embeds the
  blob (`include_bytes!`), and a browser host loads it once for all pages.
  The blob is one byte array with no relocations, unlike baked statics on
  a 64-bit PIE.
- **Compiled data with `datagen`.** The host links ICU4X compiled data
  (`ICU4X_DATA_DIR` to choose locales, as `subset-data` does) and
  serializes payloads with `postcard::to_allocvec` on first request. This
  needs only databake. It is what a Rust host that already links ICU4X
  compiled data (Blitz/Parley: icu_segmenter, icu_properties,
  icu_normalizer) could do to share that data.

Either way the guest ABI above stays the same. Its marker ids are ICU4X's
hashes, so host and guest must agree on marker versions (`V1`, `V2`).
ICU4X's provider modules guarantee that the serde representation of data
structs is stable, and incompatible changes get a new marker version, so a
2.4 host can serve a 2.3 guest the markers they share.

## Implementation status

Branch `agent/intl`. The pieces follow the design below:

| Piece | Where |
| --- | --- |
| Engine (ICU4X 2.3, no locale data), `src/intl.wasm` | `crates/intl`, `scripts/build-intl.sh` |
| Host data and locale services | `crates/intl-host` (markers from `scripts/generate-intl-markers.py`) |
| Runtime half: placeholder memory, stubs, host imports, natives | `src/intl.rs` |
| JavaScript layer (ECMA-402 order of operations) | `src/intl.js` |
| Reachability: `Feature::Intl` (`Intl`, `toLocaleString`, `toLocaleDateString`, `toLocaleTimeString`, `localeCompare`) | `src/feature_use.rs` |
| Linking engines with host imports (shared with the Temporal lane) | `src/regex_engine.rs` |

The engine imports its memory and exports it as `ferroscript.intl.memory`,
where the `ferroscript:intl` host functions write payloads. It is a
first-use engine (docs/lazy-engines.md):

- A whole module links it statically where the analysis allows. Its
  imports then resolve to the runtime's own `ferroscript:intl` imports.
- The shared runtime for script units always carries Intl's JavaScript
  layer, but only a placeholder for the engine. The host compiles the
  engine (cached as `runtime-engine-Intl-*.cwasm`) and instantiates it into
  the store on the first call.

On this machine the first load took 763 ms to compile and 2.3 ms from the
cache, plus 0.1 ms to instantiate (`FERROSCRIPT_ENGINES_DEBUG=1`). A host
without the engine throws "Intl is not available in this host".

Like Temporal's, the Intl analysis does not treat computed keys or
key-reading reflection as triggers. Without Intl, `toLocaleString` keeps its
locale-independent version, so a program that reaches it only through a key
assembled at run time still works. With the RegExp rules, 5 of the 6 Zoo
workloads would have linked Intl. The default locale is `en-US`, except
under the CLI's `run`, `repl` and `serve`, which follow the system locale
(`FERROSCRIPT_INTL_LOCALE` overrides both). That keeps Test262 independent
of the machine.

### Step 1: locales, NumberFormat, PluralRules

Implemented:

- `Intl.getCanonicalLocales`, `supportedLocalesOf`, and CanonicalizeLocaleList
  and ResolveLocale (lookup matcher, `-u-nu-`) through the host.
- `Intl.NumberFormat`: decimal and percent styles, all digit and rounding
  options (increments, modes, priority, trailing zeros), sign display,
  grouping, scientific, engineering and compact notation, `format`,
  `formatToParts`, `formatRange`, `formatRangeToParts`, `resolvedOptions`.
- `Intl.PluralRules`: cardinal and ordinal, notation, `select`,
  `selectRange`, `resolvedOptions`.
- `Number.prototype.toLocaleString` and `BigInt.prototype.toLocaleString`.

The REPL does not have Intl yet: the first cell could carry the layer, but
using Intl in a later cell faults in the engine's memory, because the REPL's
cross-cell engine sharing does not yet handle an engine with host imports
and a host-visible memory export.

Not yet: currency and unit styles (icu_experimental), localized NaN,
numbering systems outside ICU4X's digit data, range affix collapsing, the
legacy `Intl.FallbackSymbol` constructor chain, and `Intl.Locale` objects in
locale lists.

Measured (shipping configuration, units):

| intl402 selection | Variants passing |
| --- | ---: |
| NumberFormat, PluralRules, Intl/getCanonicalLocales, Number, BigInt | 582 of 720 |

| Cost | Bytes |
| --- | ---: |
| `src/intl.wasm` | 94,319 |
| `print(1)` whole module | 890,545, unchanged (as are the six Zoo workloads) |
| `(1234.5).toLocaleString('en-US')` whole module | 1,058,125 (+167,580: engine and the lowered JavaScript layer) |
| the same as a linked unit | 11,348 (+184 over `print(1)`) |
| CLI binary | 101,339,120 (+20.5 MB over trunk; see "Host data" below for the subset) |

Current NumberFormat style support and its measured costs are tracked in
[NumberFormat currency and unit styles](intl-number-styles.md):

| Style | format / parts | ranges |
| --- | --- | --- |
| decimal, percent | supported, with the data gaps documented there | localized ranges, affix collapsing and approximation |
| currency | symbol/narrowSymbol/code/name, accounting, ECMA-402 rounding | localized ranges, affix collapsing and approximation |
| unit | every sanctioned simple and per-compound unit, short/narrow/long, CLDR plural patterns | localized ranges, plural selection, collapsing and approximation |

### Step 2: DateTimeFormat and Date's toLocale*String

Implemented:

- `Intl.DateTimeFormat`. The JavaScript layer reads every option in the
  specification's order and resolves `ca`, `hc` and `nu`. The component
  options (or `dateStyle`/`timeStyle`) become one ICU4X composite field set:
  date fields, one length, time precision, time zone style, year style.
  The engine formats through the `_unstable` constructor over
  `as_deserializing()`, as the measurements recommended.
- `format`, `formatToParts` (with `fractionalSecond`), `resolvedOptions`,
  and `formatRange`/`formatRangeToParts` as a plain range of two formats.
- Time zones from the host's system database (jiff 0.2.38, the version and
  features the Temporal lane uses). The default zone is `UTC`, as Date's
  local time is on this runtime. Offset zones (`+05:30`) are supported, and
  identifiers keep their case-corrected spelling (`Asia/Calcutta` stays
  `Asia/Calcutta`). Payloads carry ICU4X's checksum where a marker requires
  one (the `data_checksum` import).
- `Date.prototype.toLocaleString`, `toLocaleDateString`,
  `toLocaleTimeString`.

Approximations, and what is not done yet:

- ICU4X's skeletons have one length for every field and no lone day
  period, and ICU4X needs an hour with minutes or seconds, so some
  component combinations format a nearby pattern.
- Range collapsing (`Jan 3 – 5, 2019`) needs ICU4X's range formatter
  (`unstable`).
- Years far from 1970 at the edges of the time value range are rejected.
- Temporal objects need agent/temporal.

| intl402 selection | Variants passing |
| --- | ---: |
| DateTimeFormat and Date | 330 of 514; 124 of the failing variants need `Temporal` |
| NumberFormat, PluralRules, getCanonicalLocales, Number, BigInt | 582 of 720 (unchanged) |
| core `toLocale*String` of Date, Number, BigInt, Array and TypedArray | 134 of 134 |

| Cost | Bytes |
| --- | ---: |
| `src/intl.wasm` | 235,146 |
| `print(1)` and the six Zoo workloads, whole modules | unchanged |
| a whole module using `toLocaleString` or DateTimeFormat | 1,236,798 to 1,237,154 (+346 KB: the whole engine and JavaScript layer) |
| the same as linked units | 11,348 and 13,361 |
| `DateTimeFormat` in `de` (long date) and `ja` | 16 requests, 513 bytes of payloads |

Every whole module that reaches Intl carries the whole engine, because the
link-time pruning measured above is not implemented yet. That is the next
size step for whole modules: pruning to NumberFormat alone would keep about
49 KB of the engine's code.

### Host data: a default locale set

The host no longer links ICU4X's compiled data for every locale.
`crates/intl-host/build.rs` iterates that data at build time and
serializes the payloads of a default locale set into one blob. lib.rs
serves from the blob with ICU4X's locale fallback: binary searches, then
the fallback chain for the marker's priority. It hands out slices of the
blob, with no encoding, allocation or cache at run time, and no
relocations in the binary.

The default set is the languages of the 46 tags the design measured,
each with all its regional and script variants, plus every ancestor in
ICU4X's fallback chains. Without the variants, `ar-EG` lost its own digits
to `ar`'s. Also included:

- any tags in `FERROSCRIPT_INTL_LOCALES`, the explicit way to add locales
  at build time;
- the root and every region-only identifier (`und-SA`).

The build machine's locale plays no part, so the binary is the same
whatever `LANG` or `LC_*` say. A system locale outside the set falls back
at run time by ECMA-402's lookup (to its language, else to `en-US`).

That is 132 data locales. Two Cargo features change it:

- `intl-all-locales` (on `ferroscript`) keeps every locale;
- `intl-segmenter-dictionaries` adds the word segmentation dictionaries and
  LSTM models. They are not locale data, and only `Intl.Segmenter`'s word
  granularity needs them, for Chinese, Japanese and the Southeast Asian
  scripts.

The available locales are the blob's locales, each also with its likely
region (`en-US`). A script locale is also available under its region alone
when that implies the script (`zh-TW` for `zh-Hant`).

| CLI configuration | Blob | CLI binary |
| --- | ---: | ---: |
| default set (132 locales) | 6,127,830 | 89,122,304 |
| `intl-all-locales` (273 locales) | 15,394,417 | 98,389,776 |
| `intl-all-locales,intl-segmenter-dictionaries` | 19,484,361 | 102,479,632 |
| previous step: compiled data for every locale and marker | | 101,808,656 |

Intl's share of the default CLI is about 6.6 MB:

- the blob (6.13 MB);
- the embedded engine (0.24 MB);
- the host code and locale-service data (0.22 MB: icu_locale's aliases
  and likely subtags, the fallback data, jiff).

The default blob by component (payload and key bytes, 47-tag languages):

| Component | Bytes |
| --- | ---: |
| number, plural, date-time, time zone and calendar data (the design's 0.97 MB estimate) | 1.10 MB |
| currency names and patterns | 1.02 MB |
| collation (and the normalizer data it uses) | 1.06 MB |
| display names | 0.92 MB |
| units | 0.28 MB |
| relative time, lists, segmenter rules, case mapping, locale | 0.23 MB |
| index (keys and payload table) | the rest |

Test262 intl402 results are the same with the default set as with every
locale: 582 of 720 and 330 of 514.

After the Temporal merge (test262/trunk c1b5f83), DateTimeFormat and
Date pass 348 of 514. 80 of the remaining failures format Temporal
objects, which DateTimeFormat does not handle yet.

### Step 3: Collator and String.prototype.localeCompare

`crates/intl/collator.rs` compares with ICU4X's collator, directly on the
UTF-16 code units of both strings, lone surrogates included. ICU4X
compares canonical decompositions, so canonically equivalent strings still
compare as 0, as they did with the normalizer.

ECMA-402 options map to ICU4X as follows:

- sensitivity: `base` is primary strength, `accent` secondary, `case`
  primary with the case level, `variant` tertiary;
- `ignorePunctuation` is alternate handling `shifted`, with the locale's
  own default (`true` for Thai);
- `numeric` and `caseFirst` come from options or `-u-kn`/`-u-kf`, and the
  collation from `-u-co` (or the `collation` option) when the host has that
  tailoring.

The JavaScript layer computes the engine operands once per collator. The
engine caches up to 8 collators by locale and options, most recently used
last. Payloads stay in the provider's bounded cache, so an evicted collator
is rebuilt without new host requests.

`localeCompare` creates a collator as ECMA-402 says. With no options and
the locales undefined or a string, creating one is not observable. The
layer then reuses the previous such collator, so a sort calling
`a.localeCompare(b)` resolves its locale once instead of once per
comparison.

`localeCompare` is now an Intl entry point, and it stays a normalizer
entry point. A computed key with a known prefix (`'a'['loc' + k]`) does
not link Intl, but it can still reach the runtime's own `localeCompare`,
which needs the normalizer. Where Intl is linked, its collator replaces
that method in every realm, so the normalizer would only be needed for
`normalize`. Deciding the normalizer after Intl that way would save its
122.5 KB in programs that call `localeCompare` but not `normalize`. It is
not done yet.

Gap: ICU4X's compiled data has no `search` collations. `usage: "search"`
is reported in `resolvedOptions` but compares like `sort`
(intl402/Collator/usage-de.js). Fixing that needs datagen from the CLDR
sources.

Test262: intl402/Collator 126 of 130 and String/prototype/localeCompare 20
of 20. The other failures are `usage-de.js` and `proto-from-ctor-realm.js`,
which needs the new target's realm when its `prototype` is not an object.

| Measure (whole module) | Before | Collator |
| --- | ---: | ---: |
| `src/intl.wasm` | 235,193 | 312,003 |
| `print((1).toLocaleString())` over `print(1)` (907,498) | +346 KB | +435 KB (1,342,904) |
| `print('a'.localeCompare('b'))`: links Intl besides the normalizer | 1,029,981 | 1,465,359 |
| its uncached `run --link whole`: peak RSS, wall time | 1.14 GB, 6.6-6.9 s | 1.41 GB, 8.3-8.6 s |

So a program that calls `localeCompare` grows by 435 KB. Its first
whole-module run costs about 270 MB and 1.6 s more, almost all of it
Wasmtime compiling the larger module. Linked units pay nothing extra: the
shared runtime carries the layer, and the engine loads on first use.
Pruning the engine per program (below) is the fix for whole modules.

### Step 3: ListFormat

`crates/intl/list.rs` formats with ICU4X's list formatter. It returns
only the pattern's literals, one more than there are elements, separated
by U+001F. The JavaScript layer puts its own element strings between them
for `format` and `formatToParts`. Elements therefore come back exactly as
given, whatever code units they contain. The engine still receives the
elements, as one concatenated string plus their lengths, because some
locales pick the pattern from the next element (Spanish "y"/"e",
"o"/"u"). It caches up to 4 formatters by locale, type and style.
`StringListFromIterable` closes the iterator on a non-string element, as
the specification says.

Test262: intl402/ListFormat 160 of 162; the other two are
`proto-from-ctor-realm.js`. `src/intl.wasm` grows by 20,648 bytes, to
332,651.

### Step 3: RelativeTimeFormat

`crates/intl/relative.rs` loads only the pattern data: one of 24 markers
(8 units × 3 styles). It caches up to 4 of them, each with its locale's
cardinal plural rules. It returns either the named relative time
(`numeric: "auto"`, such as "yesterday") or the pattern for the value's
plural category. It rounds the value as the default NumberFormat and
PluralRules do: at most 3 fraction digits, half expand.

The JavaScript layer formats the number with its own NumberFormat, built
as ECMA-402 says from the locale and the numbering system. It puts that
number, or the number's parts each tagged with `unit`, into the pattern.
Some patterns have no number at all (Arabic's "one second ago"), and those
come back as a single literal.

Test262: intl402/RelativeTimeFormat 158 of 160; the other two are
`proto-from-ctor-realm.js`. `src/intl.wasm` grows by 13,264 bytes, to
345,915. With ListFormat and RelativeTimeFormat, `print((1).toLocaleString())`
is 1,398,332 bytes, 491 KB over `print(1)`.

## Fetched crates

Fetched on 2026-10-30 with network access, after the user approved it. Each
version is pinned exactly in the 2.3 family. Utility crates the cache
already had stay at the versions every other lockfile uses (icu_provider
2.4.0, icu_locale_core 2.4.0, zerovec 0.11.9); `icu_pattern` and
`fixed_decimal` were pinned back to the cached 0.5.0 and 0.7.2 with
`cargo update -p NAME --precise`. Afterwards everything builds with
`--offline --locked`.

The 17 downloaded crates (sha256 as in the lockfiles, verified against the
`.crate` files):

| Crate | Version | sha256 |
| --- | --- | --- |
| `databake` | 0.2.1 | `74d4b1db5ca40636726f1f73daff0d626accbd49bcd8136fcade87d7cf1e6bbb` |
| `databake-derive` | 0.2.2 | `495503291b258422ea2bb9863d9f4e31eadbc5bcbdbe8b721769fa2c98dc4d41` |
| `icu_casemap` | 2.3.0 | `f2edfd120d8445de853cf53a1abec916f638f933a70a6f4bf8f7e2d7b7f884e9` |
| `icu_casemap_data` | 2.3.0 | `059fcda0fc8d33effc6633a8cf0d8a3c17caf7d7c91918fba9918744f501e4e8` |
| `icu_collator` | 2.3.1 | `08984ed58ac439ebf3e13d2cf26b0c46a60afcd21721c1d14087c0b240344dda` |
| `icu_collator_data` | 2.3.0 | `f7d7e54efdddeb1208c08dd5d32b53a879ac00d2d3d051b2255fd26821d16368` |
| `icu_experimental` | 0.6.0 | `7c09609ad18e249b97a0afa20e19502c4d11ab039e6e35f5ecf48bebd4eedd7e` |
| `icu_experimental_data` | 0.6.0 | `377481a8935d6774f410424d79a6dc8a09d9bd8def9560cff17abe755a246280` |
| `icu_list` | 2.3.0 | `5a5c625125085fac4bf9ad111888a90c6ab9dc7bcaec392ca79cab417f46e3fb` |
| `icu_list_data` | 2.3.0 | `4ffef91ee351bd195a803115615a034dfb9f02bb48850980548c31cb78568a91` |
| `icu_locale` | 2.3.1 | `785f595c61ef57169a467eeed7b4b6936a66f6cacbb116a96ee86da983251bf4` |
| `icu_locale_data` | 2.3.0 | `d37d91460e362a5cf58907cd7ce871411775ee6294e49a5cc8e6cec16dfa75ea` |
| `icu_segmenter` | 2.3.0 | `82d07aafccd67af15d02512a6adf5896fbc5ed00f2e99b471d2efa14016db3db` |
| `icu_segmenter_data` | 2.3.0 | `ae293c039020f9ec10710af98d29ce6aa2051486638b49c9a6409f3b4a9e98ad` |
| `utf16_iter` | 1.1.0 | `1c7de35d9d8757dbc1f5125dc8b51438c68b4430546a735c3a9b91aaaaf9a18a` |
| `utf_types` | 1.0.0 | `3a3b425286980a367278453f3b6d28cdcb134b574e5a35824a6ff5eebad50bb6` |
| `write16` | 1.0.0 | `d1890f4022759daae28ed4fe62859b1236caebfc61ede2f63ed4e695f3f6d936` |

The other new lockfile entries were already cached: the 2.3 components and
their `_data` crates, `icu_locale_fallback` 2.3.0, `erased-serde` 0.4.11,
`typeid`, `num-rational`, `calendrical_calculations`, `core_maths`,
`regex-automata`, `thiserror`. The main `Cargo.lock` only gains entries (37
packages, none changed). `crates/intl/Cargo.lock` starts from the
normalizer's.

To reproduce in another checkout, run `cargo fetch --locked` once with
network access in the repository root and in `crates/intl`. Cargo checks
every download against these checksums.

**Not fetched, because the design does not need them.** The host serves
payloads by serializing ICU4X's compiled data (`datagen` features, which
need only databake). So the blob pipeline (`icu_provider_blob`,
`icu_provider_adapters`, `icu_provider_export`, `icu4x-datagen`,
`icu_provider_source`) and the CLDR and ICU archives it reads are not
needed. The compiled data crates were generated from CLDR 48.2.1, ICU
release-78.1rc and LSTM segmenter models v0.1.0 (their crate docs). If the
blob pipeline is wanted later (smaller host binaries, no relocations), those
are the source versions to download:

- cldr-json `48.2.1` (github.com/unicode-org/cldr-json/releases);
- icuexport `release-78.1rc` (github.com/unicode-org/icu/releases);
- the segmenter LSTM models `v0.1.0` (github.com/unicode-org/lstm_word_segmentation/releases).

Record their hashes when that happens.

## Design

### Engine and linking

- **One engine module.** `crates/intl` would be a `no_std` cdylib like
  `crates/normalizer`, with every component on one version family. Its
  exports are C-ABI functions over buffers in its own linear memory, and
  its two imports serve data.
- **Linking into the runtime.** The runtime declares a placeholder memory
  `fs-intl:memory` and stubs `fs-intl:NAME`, as for the other engines.
  Two changes to `src/regex_engine.rs`:
  - *Imports.* An engine may not import anything today. The runtime would
    declare the `ferroscript:intl` host imports itself when it declares
    the Intl stubs. The linker maps the engine's imported function indices
    to those runtime imports, which are already in the runtime's index
    space, so the runtime's sections are still copied byte for byte.
  - *Memory.* The engine memory stays exported (`fs-intl:memory`) so that
    the host can write payloads into it.
- **Pruning.** The linker keeps only the functions reachable from the
  stubs the runtime declares, plus the element table ("One engine, pruned
  per program").
- **Linked units and R.** A runtime for script units (docs/runtime-split.md)
  links the whole engine, as it does the RegExp engine and normalizer.
  Units then carry no Intl code, and R's native code is cached, so Intl
  costs nothing per program with `run` (linked by default) or in the
  browser, where R is shared by every page. Expected cost: R grows by the
  engine (206 KB for the 2.3 components, plus segmenter and future
  components) and its first compile by about 0.2 s, once per host.
- **Whole modules (`compile`)** decide per component with the analysis
  below. Without the analysis, every whole module would link the engine.
  Note that a whole module that uses Intl already depends on a host
  implementing `ferroscript:intl`.

### Reachability (src/feature_use.rs)

Each component becomes a `Feature` with its own entry names, sharing
`COMMON_TRIGGERS`, the computed-key rules and the dynamic-code rules:

| Feature | Entry names |
| --- | --- |
| Intl glue (constructors, options, ResolveLocale) | `Intl` and every entry below |
| NumberFormat (decimal, plurals) | `NumberFormat`, `toLocaleString` |
| PluralRules | `PluralRules` |
| DateTimeFormat (datetime, calendar, time) | `DateTimeFormat`, `toLocaleString`, `toLocaleDateString`, `toLocaleTimeString` |
| Segmenter | `Segmenter` |
| Locale services (host calls) | `Locale`, `getCanonicalLocales`, `supportedLocalesOf`, `supportedValuesOf` |
| Calendars (Temporal) | the Temporal entry points that accept a calendar |

Soundness follows the same argument as for RegExp. Intl's properties are
non-enumerable built-ins, so `Object.values(Intl)` and `for-in` yield none,
and `getOwnPropertyNames` and `ownKeys` are common triggers. Two prelude
facts must be checked by tests as they are for RegExp:

- The preludes *define* `toLocaleString` and its siblings by name
  (`src/javascript.js`, `prepend.js`, `case_mapping.js`), so the existing
  "no prelude names an entry point" test must allow definitions.
- No prelude *calls* them, except `Array.prototype.toLocaleString` (and the
  TypedArray one), which is itself reachable only through the same name.

**Refine `toLocaleString` by receiver.** As a bare name, `toLocaleString`
must link both NumberFormat and DateTimeFormat (144 KB instead of 46 KB).
A sound refinement applies when *every* appearance of the name is a call
whose receiver is provably a non-string primitive. Such calls reach only
Number, BigInt, Boolean or Symbol `toLocaleString`, so DateTimeFormat is
not needed. The analysis already tracks bindings that hold only non-string
primitives (for harmless keys); a numeric literal or such a binding as the
receiver qualifies.

### Runtime side and objects

- **Option reading stays in the runtime.** ECMA-402 reads options in
  specified order through getters and `ToString`/`ToNumber`, which can run
  user code, so the runtime must do it. To keep that code small in every
  program that links it, make option reading table-driven: one generic
  `GetOptionsObject`/`GetOption` interpreter over a compact descriptor per
  constructor (name, type, allowed values, default). It passes the
  resolved values to the engine as a few bytes. The objects keep their
  resolved locale and options in internal slots, which `resolvedOptions`
  needs anyway.
- **Formatter lifetime.** Wasm GC has no finalizers, so the engine cannot
  know when an `Intl.NumberFormat` dies. Like compiled RegExp programs
  (docs/regexp-engine.md), engine formatters live in a bounded LRU keyed by
  (component, resolved locale, resolved options). An object holds a handle
  and recreates its formatter from its slots after eviction. Recreating is
  cheap: 1.0 us for NumberFormat from cached payloads in the prototype.
  `toLocaleString` without an object uses the same cache. Bound both the
  payload cache (bytes, since time zone name payloads are 8-16 KB) and the
  formatter cache (count).
- **Number input.** The runtime already produces the exact decimal digits
  of a Number (`toFixed`, `toPrecision`, docs/test262-number-formatting.md),
  so the engine takes a digit string (`Decimal::try_from_utf8`) and needs
  no float-to-decimal code. BigInt passes its decimal digits the same way.

### Locale selection

- **The host decides the default locale.** A browser uses the user's
  languages (the `Accept-Language` list). The CLI uses `LC_ALL`, then
  `LC_MESSAGES`, then `LANG` (`en_US.UTF-8` becomes `en-US`, `C` or
  `POSIX` becomes `en-US`), with `en` as a fallback. The default must be an
  available locale (Test262 `default-locale-is-supported.js`), and the
  Test262 executor should pin it (`en-US`) so results do not depend on the
  machine.
- **The host owns locale services.** The host knows which locales it has
  data for, and it already links ICU4X, so it provides through host calls:
  CanonicalizeLocaleList (syntax, aliases, and the error for invalid
  tags), ResolveLocale with `localeMatcher` "lookup" and "best fit" per
  constructor, `supportedLocalesOf`, `Intl.Locale` maximize and minimize,
  and the locale-info getters (week data from `calendar_week_v1`, text
  direction, hour cycles, calendars). In the guest this would be the
  `locale` component (66 KB of code with the base) plus 87 KB of data on
  first use, and every constructor needs it. As a host call it is one
  crossing per constructor with a short tag.
- **Unsupported locales fall back per specification.** ResolveLocale's
  LookupMatcher strips subtags, then uses the default locale. The resolved
  locale reported by `resolvedOptions().locale` is the negotiated one.
  Data fallback inside ICU4X (`en-AU` to `en-001` to `en`) is separate and
  invisible.
- **Unicode extensions are applied by the engine.** `-u-nu-`, `-u-ca-`,
  `-u-hc-` and `-u-co-` are validated against the host's supported values
  (`supportedValuesOf`), and the engine passes them to ICU4X preferences.
- **A host without Intl data.** A whole module run by a host that does not
  implement `ferroscript:intl` would fail to instantiate. If that matters,
  the engine can carry root (`und`) data for each linked component
  (about 1-16 KB, the `und` column above) and treat a missing host as
  "every request returns -2". Then `und` is the only available locale.

### Segmenter

ICU4X's dictionary and LSTM word segmenters load their data at
construction. For `Intl.Segmenter(..., {granularity: "word"})` that would
copy 3 MB (dictionaries) or 2.3 MB (LSTM plus the CJ dictionary) into the
guest, even for ASCII text. The engine should instead:

- construct `WordSegmenter::try_new_for_non_complex_scripts` first;
- build the full segmenter only when a `segment()` input contains a script
  that needs it (Han, Hiragana, Katakana, Thai, Lao, Khmer, Myanmar), found
  by a scan of the UTF-16 input.

Grapheme and sentence segmentation need 11-15 KB of locale-independent
rules each.

A browser whose text layout already links ICU4X's segmenter has all of
this data in its binary. Two caveats:

- Parley 0.12 depends on icu_segmenter `^2.3.0`, which resolves to 2.4
  offline, so marker versions must match what the engine requests.
- For such a host, segmentation could also be a host service: text in,
  boundaries out, no engine code. Not measured.

### Time zones and Temporal

- **Time zone data stays the host's.** Following the Temporal decision
  (host-provided IANA data), the host gives UTC offsets and canonical zone
  ids. The engine needs ICU4X's time zone data only for `timeZoneName`
  formatting: `TimezonePeriodsV1` (6.8 KB, once) plus per-locale names. It
  maps IANA ids to BCP-47 ids with `IanaParser` (9.5 KB, once).
- **Calendars can come first.** `icu_calendar` is the cheapest component
  (20 KB of code over the base, essentially no data), and it covers the
  1,548 intl402 Temporal files that need non-ISO calendars. It could land
  before the rest of Intl, as the Temporal calendar backend.
- **Default calendars follow ICU4X's resolution, which may not match
  CLDR's first preference.** `ar-SA` resolved to Gregorian in the request
  log (CLDR lists `islamic-umalqura` first for SA); check this against the
  intl402 DateTimeFormat tests.

### Alternatives considered

| Option | Why not (or not yet) |
| --- | --- |
| Compiled data for all locales in the engine | 3.9 MB for the 2.3 components (3.7 MB of it data), plus 3.1 MB for word segmentation, in every program that links the engine. |
| Compiled data for a chosen locale set per program | Which locales a program will see is a run-time property (browser languages, `LANG`). It also needs a data rebuild per set. |
| One engine module per component | Repeats the 25-34 KB base and the overlapping components (DateTimeFormat contains NumberFormat), and gives each its own memory and allocator. Pruning one engine gets within 1.5-13 KB of separate builds. |
| Merge the normalizer into the Intl engine | Saves about 9 KB, only in programs that use both. Its 100 KB of baked data cannot be pruned. |
| Whole ECMA-402 as host services (host formats, guest passes values) | Smallest programs and native speed. With `externref` handles, formatter lifetime would follow the GC instead of an LRU. A JavaScript host could map it onto the browser's own `Intl`. But every host must implement ECMA-402 formatting itself, and each format call crosses the host boundary with string copies. Not measured; worth evaluating for the browser target. |
| Retry-based data loading (engine reports missing data, runtime fetches, retry) | Avoids engine imports, but reruns each constructor once per missing payload (up to 15 for DateTimeFormat). Direct imports are simpler. |

## Test262 intl402 coverage

The pinned suite has 3,382 test files under `test/intl402`, outside the main
inventory. By directory, with the component each needs:

| Directory | Files | Needs | Offline? |
| --- | ---: | --- | --- |
| Temporal | 2,029 | 1,548 non-ISO calendars (`Intl.Era-monthcode`): calendar. 177 time zones: host tzdb. 98 `toLocaleString`/DateTimeFormat: datetime. 206 other (era fields, calendar ids): calendar | yes |
| NumberFormat | 251 | 164 decimal and plurals (options, rounding, signDisplay, scientific). 16 compact: icu_decimal `unstable`. 53 units or currencies: icu_experimental. 18 formatRange: range patterns not in the offline crates | 180 of 251 |
| DateTimeFormat | 245 | 143 datetime and calendar. 68 formatRange (icu_datetime 2.3's `range` module, behind `unstable`). 34 Temporal objects | yes |
| Locale | 190 | 113 canonicalization and maximize/minimize. 77 Locale-info getters (week data, text direction, hour cycles, calendars, collations, numbering systems, time zones): locale services | needs icu_locale 2.3 |
| DurationFormat | 110 | icu_experimental (or ListFormat plus NumberFormat) | no |
| ListFormat | 81 | icu_list | no |
| RelativeTimeFormat | 80 | icu_experimental | no |
| Segmenter | 79 | segmenter | 2.4 only |
| Intl | 66 | 38 getCanonicalLocales: locale services. 25 supportedValuesOf: lists from the host and engine. 3 other | needs icu_locale 2.3 |
| Collator | 65 | icu_collator | no |
| DisplayNames | 57 | icu_experimental | no |
| PluralRules | 53 | 44 select: plurals. 9 selectRange: plural ranges (icu_plurals `unstable`) | yes |
| String | 19 | 10 localeCompare: icu_collator. 9 toLocaleUpper/LowerCase: icu_casemap | no |
| Date | 12 | datetime | yes |
| BigInt | 11 | decimal | yes |
| Number | 7 | decimal | yes |
| Array, TypedArray | 3 | decimal (and datetime for Date elements) | yes |
| FallbackSymbol | 2 | NumberFormat/DateTimeFormat legacy construction | yes |
| top-level files | 22 | locale negotiation (supportedLocalesOf, canonicalization, default locale) | needs icu_locale 2.3 |

Shared needs and the overall reach:

- **The Intl glue is a prerequisite everywhere.** 185 files include
  `testIntl.js`, and most constructor tests exercise CanonicalizeLocaleList,
  option reading and ResolveLocale: the runtime glue plus locale services.
- **Offline crates reach 2,542 files (75%).** That is Temporal (2,029),
  DateTimeFormat (245), NumberFormat without units, currencies and ranges
  (180), PluralRules (53), and Date, BigInt, Number, Array, TypedArray and
  FallbackSymbol (35).
- **Two version-aligned fetches raise that to 2,899 (86%).** icu_locale 2.3
  for the locale services adds Locale, Intl and the top-level files (278),
  and icu_segmenter 2.3 adds Segmenter (79).
- **The remaining 483 files need the crates that are not offline.** They
  are Collator (65), ListFormat (81), RelativeTimeFormat (80), DisplayNames
  (57), DurationFormat (110), String (19) and NumberFormat units, currencies
  and ranges (71).
- **These are files that become *runnable*, not expected passes.** Many
  compare exact output strings against CLDR 48 or ICU 78 data.

## Remaining costs and open questions

- **Whole modules pay Wasmtime's compile for the whole engine.** The
  shared triggers (`Proxy`, `eval`, reflection) link Intl as well as Temporal.
  tests/js/class-construction-sites.js names `Proxy`. Its whole module
  grows from 1,758,940 to 2,102,298 bytes, and its uncached run from 1.61
  to 1.84 GB peak RSS and 8.2 to 8.8 s. At 4 threads, js_regressions'
  adjacent `class-*` cases then need more than agent-cargo's default 8 GiB
  (trunk already needs 7.8 GB). The merge queue's 14 GiB passes. Pruning
  the engine per component, and loading engines on first use in linked
  mode (agent/lazy-engines), are the fixes.
- **The runtime glue is not measured.** ECMA-402 option processing,
  `resolvedOptions`, `formatToParts` arrays, `supportedLocalesOf` and the
  constructors are runtime code in every program that links them. The
  table-driven design above is meant to keep that small; measure it with
  the first component.
- **Engine stack size.** NumberFormat and DateTimeFormat ran with a 64 KiB
  stack. The deepest paths (time zone names, segmenter dictionaries) were
  not run in Wasm.
- **DateTimeFormat through host data was not run.** The hand-written
  encoders cover only the decimal markers. Construction with compiled data
  costs 8.1-8.7 us, including the format. From host data it adds 8-15
  deserializations and, when cold, as many requests (about 0.27 us each).
  Expected: about 10-15 us cold; not measured.
- **The prototype host allocates a key per lookup and encodes payloads by
  hand.** A blob-backed host removes both.
- **Linear memory only grows.** The engine's high-water mark follows the
  largest payload set cached (bounded) and the largest string formatted.
- **The 2.3 component crates must stay on one family.** icu_segmenter and
  icu_locale need 2.3 releases (or the whole family moves to 2.4, with
  Unicode 18 normalization data).
