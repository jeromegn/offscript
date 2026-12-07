# Intl constructors and information APIs

This round starts at 756a8bd8801ac70bdd069fd7fb9919af74f12107, on
`agent/intl-parts`. It does not merge the previous round's conflicting merge.
Node reference: 24.16.0, ICU 78.3 / CLDR 48.0. Engine data: ICU4X 2.3.0/2.3.1,
icu_experimental 0.6.0, plus the existing pinned CLDR JSON 48.2.1 supplement.
No ICU upgrade or new native dependency is needed.

## Specification decisions

The reference is [ECMA-402, thirteenth edition, June 2026](https://402.ecma-international.org/13.0/).
PluralRules `resolvedOptions` **does** include `notation` in Table 32 (and
`compactDisplay` when applicable). Removing it to match Node 24 would regress
the current specification. The existing field stays. AvailableLocales is
implementation-defined; LookupMatcher's result is a member of that set.
Offscript carries and advertises `en-US`; returning `en-US` for that lookup is
correct. Node PluralRules advertises a different effective set and returns
`en`. There is no specification basis for replacing every `en-US` with `en`.

Locale's current specification adds `variants` and removes `minimalDays`
from getWeekInfo. Node 24 predates these changes. The regression compares the
common firstDay/weekend fields. The current GetLocaleLanguage returns `und`
for the `und` tag; Node 24 returns undefined. These are API-version differences,
not translated-data substitutions.

## Locale

Locale is materialized when `Intl.Locale` is first read, using the runtime's
existing lazy-data-property mechanism. Reflection and freezing materialize a
normal writable/configurable/non-enumerable data property. Assignment can
replace the property without constructing the original. Its constructor and
methods have native-code Function stringification. Internal slots provide
branding and let all locale-list consumers use Locale objects without calling
an overridden `toString`.

Construction, option replacement, Unicode extension canonicalization,
accessors, maximize/minimize, toString, the seven get-information methods and
legacy getter aliases are implemented. Returned lists/records are fresh;
resolved scalar information is cached in the Locale object's slots. ICU4X
stores registered language identifiers in three bytes; unregistered 5–8-letter
language subtags are preserved, have no likely-subtag entry, and use root data
for information queries.

Existing markers supply week information, script direction, numbering digits
and collations. Calendar preferences need the complete regional list rather
than the preferred-calendar-only marker. Hour-cycle preferences come directly
from CLDR timeData instead of formatting two hours and attempting to recognize
ASCII digits (which misidentified Arabic 12-hour output). Both are generated
into `parts-supplement.bin` by `scripts/generate-intl-number-data.py`.

The generator uses the same CLDR 48.2.1 archive and pinned SHA-256 as the
number supplement: `6435a529c9be2f9cbc57ba9d0e577c9c4aca90c109bb7156a4f057dfaf2a626f`.
Run it with `--fetch --parts-output crates/intl-host/data/parts-supplement.bin`
to obtain the archive explicitly; subsequent regeneration is offline. Ordinary
Cargo builds never download CLDR. Only compact generated fields are checked
in. The Unicode Data Files and Software License V3, already carried at
`crates/intl-host/data/UNICODE-LICENSE.txt`, permits carrying this data.

Time-zone territories use the host's IANA `zone.tab`, alongside the existing
system-IANA offset service. The table is read only on first getTimeZones use,
filtered against the installed database, sorted and retained as one bounded
system catalogue. No implicit likely region is used by getTimeZones.

Known reference differences: en-US getTimeZones uses modern primary
`America/Indiana/Indianapolis` and `America/Kentucky/Louisville`; Node's older
CLDR primary aliases are `America/Indianapolis` and `America/Louisville`.
Arabic written in Latn additionally offers ICU4X's supported `compat`
collation, whereas Node offers only `emoji,eor`. Unknown calendar `foo` is a
valid Unicode type: construction succeeds; Node's getWeekInfo throws when that
extension is present, whereas the specification's week algorithm is independent
of calendar selection. Tests isolate those accessor cases.

No new Cargo feature is required, including `default-features = false`.
The data and cost tables below cover the finished implementation. Existing
language/region/script/currency name markers are already carried; their bytes
are not counted again as new data. The measured default-set additions remain
below the 200 KiB stop condition, including DisplayNames.

## supportedValuesOf

All six keys return fresh sorted arrays, with RangeError for other keys.
The function itself is lazy and its native function cannot be constructed.
Calendar identifiers are the 16 calendars accepted by DateTimeFormat's
calendar resolver; generic `islamic` and `islamic-rgsa` are not advertised
because this engine has no observational Hijri implementation. Collations and
numbering systems enumerate the actual carried marker attributes. Currency
lists the 153 current tender codes from pinned CLDR currencyData (no `_to`,
not `_tender:false`), rather than presenting historical or private codes as
current currencies. NumberFormat still accepts arbitrary well-formed codes,
as required, and falls back to their ISO spelling. Node's list has 162 entries. This implementation's catalogue policy is
current-tender-only; non-tender fund, metal and test codes are not advertised.
Their well-formed codes remain accepted by NumberFormat and DisplayNames. Primary IANA region/Zone names plus UTC are
listed; links remain accepted by the constructors but are not repeated.

The generated current-currency catalogue adds about 650 bytes, shared by both
locale sets. The other lists reuse existing identifiers and host IANA metadata;
no locale payload is decoded to enumerate digits or collations. Each of the
four generated/enumerated strings is cached only after that key is requested.

## DisplayNames

The lazy constructor supports language, region, script, currency, calendar and
dateTimeField, all three widths, languageDisplay dialect/standard, fallback
code/none, of and resolvedOptions. It uses carried ICU4X display-name markers,
CurrencyDisplaynameV1 and the pinned supplement for calendar/date-field names
and localePattern/localeSeparator. There are no translated names in source.
Short region names equal to the code (for example English `US`) are omitted
by ICU4X's experimental map; a generated list of these identities restores
the CLDR entry without a locale-specific source table.

Language names follow [CLDR's locale display-name algorithm](https://www.unicode.org/reports/tr35/tr35-general.html#Locale_Display_Name_Algorithm):
longest dialect match consumes its subtags; remaining qualifiers use localized
names and localized composition/separator patterns. Nested parentheses become
brackets. For en, zh-Hant-TW, Node returns `Chinese (Traditional, Taiwan)`;
Offscript returns `Traditional Chinese (Taiwan)`, using the carried zh-Hant dialect
entry. This is an ICU naming-algorithm difference, not a claim that one
translation changed in CLDR. Regressions use zh-Hant and independent multi-part
Serbian cases where both implementations agree. Standard languageDisplay
retains the independent script/region qualifiers.

Node 24's region/script/calendar of() lookup does not normalize case:
`of('us')` is `us`, `of('latn')` is `latn`. The current specification requires
`US` and `Latn` before lookup; Offscript returns `United States` and `Latin` in en.
Tests use canonical case for exact Node output. Calendar codes are lowercased,
without applying Locale's calendar aliases, as CanonicalCodeForDisplayNames
requires. Locale's boolean Unicode-type spelling (`-u-ca` etc.) also now
correctly exposes `true` through the corresponding accessor.

Resolved name maps/patterns are retained per object in a cache bounded to 32
objects, with full locale/options checks on identity. Currency objects cache
at most 16 requested names. A further per-object result cache holds at most
16 names, each with code plus result at most 1,024 UTF-8 bytes (512 KiB
maximum across 32 objects). Repeated of calls reuse name resolution. Eviction only causes reconstruction; objects own
no unbounded process-wide roots. Name data loads on first of(), not namespace
touch or construction. No feature or native dependency was added.

## Segmenter

All three granularities, supportedLocalesOf, segment(), containing(), independent
iterators and word-only isWordLike are implemented. Boundaries and indices use
UTF-16, including lone surrogates. Iterator prototypes inherit the realm's
intrinsic Iterator prototype without consulting a mutable public iterator.
Methods and constructor stringify as native code.

No segmenter data bytes were added: the host already carries grapheme, word,
sentence and locale override markers. Graphemes request only their own marker.
Words use ICU4X's non-complex-script constructor by default. Dictionary-based
breaking is selected only when the existing `intl-segmenter-dictionaries`
feature is enabled; it uses the already-supported dictionary markers. There
is no English dictionary substitution. With the feature off, ICU4X's Unicode
rule/grapheme fallback can split Chinese/Japanese and Southeast Asian text more
finely than Node; choose the feature for dictionary-level word boundaries.

ICU4X V1 word_type reports the final code point's status, so a word ending in
an Extend character (a + combining diaeresis, or Hindi vowel signs) incorrectly
reports non-word. The crate derives the segment's status from the same carried
Unicode word property/status table when the iterator reports non-word. No
hand-written script ranges or new property payload are needed.

There are at most 16 cached formatter objects, checked by identity, locale and
granularity. Each Segments object computes its boundaries on first iteration
or containing use and shares them between its iterators. containing searches
those boundaries in logarithmic time. Iterator completion drops its Segments
reference. Boundary storage is proportional to that object's input; it adds no
process-wide input cache. The existing Intl ABI scratch buffers shrink on a
subsequent smaller operation, so large segmentation requests temporarily retain
the last wire buffer until the next operation, as other Intl calls do.

## DurationFormat

The lazy constructor supports long, short, narrow and digital styles, all ten
per-unit style/display pairs, fractionalDigits, numberingSystem, format,
formatToParts, resolvedOptions and supportedLocalesOf. It reads duration fields
in alphabetical order with immediate integer conversion, then validates signs
and the specification's magnitude bounds. String input throws RangeError;
other non-object input throws TypeError. Negative signs appear only on the
first displayed field, including a displayed negative zero.

Duration uses the existing NumberFormat unit/rounding/parts pipeline and
ListFormat patterns, with separators/hour padding read through the already
carried DigitalDurationDataV1 marker. ICU4X's experimental duration API is not
used wholesale: its validator documents a TwoDigitHours divergence, and its
default digital visibility condition uses an always-true disjunction. Explicit
ECMA-402 resolution here also preserves the engine's repaired NumberFormat
parts and symbol behavior. No new duration data or feature is required.

Fractional subsecond groups are combined with exact BigInt arithmetic and
formatted from a decimal string, avoiding Number precision loss. Ordinary
integer fields do not allocate BigInts. The normal magnitude check uses a
Number fast path; a conservative band near 2^53 seconds uses exact arithmetic.
Each object retains at most ten lazily initialized private NumberFormat slot
records and its immutable list options. Formatting reuses them. A single-item
result needs no list data. The string path does not construct JS parts objects.
Shared native formatter/data caches retain their existing explicit bounds.

Node 24 formats `{seconds:NaN}` as an empty string. Current ToIntegerIfIntegral
requires RangeError, which Offscript throws. Agreement fixtures use infinities and
non-integral fields for invalid-number coverage. The existing NumberFormat
non-default-system data gap also applies here: en+arab digital
`1h 2m 3.004s` is `١:٠٢:٠٣.٠٠٤` here versus Node `١:٠٢:٠٣٫٠٠٤` (negative
Node output additionally starts with ALM). The pinned JSON omits that symbol
set; no guessed Arabic/English cross-locale substitution is introduced.
Default ar-EG, its signs and fractions, and explicit en+thai are regressed.

The 400-row duration option matrix in `bench/intl/parts/duration-options.js`
finds 18 Node differences, all the same older numeric-grouping behavior:
with long style, numeric seconds and a preceding text-style `2 hours`, Node
writes `2 hours:3.456789123`; Offscript writes `2 hours, 3.456789123`.
Current FormatNumericUnits starts with hoursFormatted=false when the first
numeric unit is seconds (or minutes), so that earlier text unit belongs to a
separate ListFormat item. Offscript follows that algorithm. This is recorded
separately from the exact-output agreement fixture, not hidden by altering
locale data.

Locale region preferences also honor sd when no explicit region is present,
canonicalize subdivision region aliases, and ignore an rg override for which
no territory data exists. A bare unregistered language has region 001, rather
than inheriting und's likely US region. Explicit Zzzz remains an unknown script
for text direction; it is not replaced by a likely Latin script. Node 24
returns ltr for en-Zzzz while the current script-metadata algorithm returns
undefined here. For en-u-sd-gbeng, Node's hour information is h12; current
RegionPreference selects GB and this engine returns CLDR's h23. The common
week/calendar fields agree and are tested. Numbering-system information uses
NumberFormat's locale lookup/default rather than an unrelated root fallback.

For the region alias en-u-rg-buzzzz, current CanonicalUnicodeSubdivision
canonicalizes BU to MM and selects h23, matching en-u-rg-mmzzzz. Node leaves
that override ineffective and returns h12. The agreement fixture uses MM.
The pinned CLDR digital-duration patterns were also checked across all 766
unit locales: their hour/minute and minute/second separators agree within
each locale (colon or full stop), so DigitalDurationDataV1's single separator
loses no separator distinction for this release.

Cold freeze, replacement and deletion are regressed before any constructor
name is read. Intl's namespace uses real dictionary descriptors for the lazy
protocol: a compact descriptor lookup is a snapshot, unsuitable for an
in-place lazy-property update. Publication mutates the original descriptor,
so freeze/seal retain their requested attributes and cannot recursively
materialize a stale accessor. This change is confined to Intl setup; ordinary
object property reads and writes gain no new branch.

Review follow-ups preserve valid unregistered 5–8-letter language identifiers
inside transformed extensions as well as in the base tag. The host temporarily
uses und for ICU4X storage, canonicalizes all other fields, then restores the
unregistered identifier; it has no alias to approximate. Information queries
discard unrelated extensions before using ICU4X data. Locale-list consumers
reuse an actual Locale object's already-canonical internal tag, removing a
redundant guest/host canonicalization round trip. Undefined information is
cached too, while returned records remain fresh.

Identical Segmenter configurations share their immutable formatter within the
16-entry object cache. Repeated same-locale construction therefore does not
reload dictionary models. Internal string parsing uses at most eight lazy,
private null-prototype separator wrappers: capturing String.prototype.split
alone does not prevent its public @@split hook from being observed. A
regression poisons that hook and the public split/toUpperCase methods.

## Constructor code lifetime

The shared runtime carries only five lazy property descriptors and a loader.
The five factory bodies live as host-held source and are compiled on the first
read of each name. The loader asks the host's dynamic compiler for a private
kind (`intl::PART_KIND`, through `intl_init` kind -6) that carries only the
part's index; the host compiles its own `part_source(index)` as
`function (context) { ... }`. It does not use the public Function
constructor, so the gates for author code do not apply to this runtime setup:
a browser CSP without `'unsafe-eval'`, Trusted Types hooks (which never see the
source or the private `context`) and `Host::allow_dynamic`. No guest string can
reach the compiler through that kind, and author `eval`/`Function` remain
gated. The loader captures private intrinsics; replacing public globals does
not alter construction. First touch therefore includes compilation; later
realms reuse the linked unit and get their own realm's factory. Source does not
enter the guest runtime when its API is untouched. A shared runtime always has
the compiler: script units cannot be linked without `dynamic::enable`.

Intl's internal property creation (CreateDataPropertyOrThrow,
CreateArrayFromList and the built-ins' DefinePropertyOrThrow) uses
`__proto__: null` descriptor literals (`createData`, `define`, `getter`), so fields a
program adds to `Object.prototype` (`get`, `set`, `value`, ...) cannot change
or break it. Options bags are still read with ordinary property lookup.

Whole-module compilation, which has no dynamic compiler, includes those same
factory bodies as static lazy factories only when the module can reach Intl.
Both modes share the implementation files in `src/intl/`. The existing five
native Intl helpers and four host imports suffice; the lazy-property protocol
uses private negative kinds of the existing initializer. No additional native
helper table entries are installed in an empty script.

The first implementation exceeded the presence budget. Moving the factory
bodies out of the shared runtime removed most of that cost. Fresh built-in
constructor descriptors now use the existing private initializer directly,
avoiding four temporary descriptor objects and four general descriptor
operations per constructor. No user-provided function or descriptor takes this
path. Short ASCII canonicalization/default-locale/lookup calls now enter the
host locale service directly, without loading the formatter engine. They use
only its reserved 0–1024-byte null-page area; a library invariant test checks
that the embedded engine's active data segments start above those buffers.
Large or non-ASCII inputs take the original path.

Lazy properties retain compact storage. Freeze/seal materialize lazy values
before applying integrity flags, and descriptor updates handle compact-map
snapshots as well as live dictionary records. This fixes cold freezing, sealing,
replacement and inherited assignment without adding branches to normal reads.

ICU4X 2.3's canonicalizer explicitly omits BCP47 type aliases (its issue 746).
The same pinned CLDR archive now generates `locale-aliases.txt`: 1,158 bytes of
Unicode/transform key-type aliases, including islamicc, boolean yes, deprecated
time-zone types and transform methods. These read-only rows are consulted only
for extension fields; no decoded alias map is retained. Regenerate with the
existing generator's `--aliases-output crates/intl-host/data/locale-aliases.txt`
option. This fixes Locale construction and all shared tag consumers together.

DisplayNames, Segmenter and DurationFormat use GetOptionsObject; primitive
options throw before inherited option getters can run. Their supportedLocalesOf
methods retain the specification's coercing option behavior. Locale information
queries cache parsed lists and week templates, returning fresh copies without
re-splitting the host's wire string on each call. Negative scalar results remain
cached too.

The primary time-zone catalogue combines zone.tab's country-specific primaries
with the host's `tzdata.zi` Zone records, intersected with the installed Jiff
database. This includes non-location Etc/GMT offsets and Factory, which Node
24's older catalogue omits. UTC aliases are represented once as UTC. The
installed source here is IANA 2026c; its source declares public-domain status.
The source file is bounded to 1 MiB and read only for this catalogue. Hosts
without tzdata.zi retain the zone.tab-plus-UTC catalogue; that reduced catalogue
is a documented platform-data limitation. All returned identifiers are accepted
by DateTimeFormat. The four computed supportedValuesOf lists are parsed once
per realm and copied for each result.

Besides the blob and generated aliases, Locale newly references ICU4X's baked
script-direction singleton, declared as 756 bytes by its generated data. The
size tables count this separately; the host-binary deltas include its linked
representation and any linker sharing.

Fresh arrays are copied from the private dense lists through the existing
initializer, using one GC array allocation and a bulk cell copy when storage is dense,
with an indexed-read fallback for descriptor-backed lists. This avoids
one general defineProperty operation and temporary descriptor per element,
without exposing the cached list or invoking mutable Array prototype hooks.
The intrinsic is private and receives only dense lists created by this layer.

## Reproduction and completed correctness checks

The code was built through `scripts/agent-cargo.sh`, in the wrapper's pinned
`test262` profile (the profile name does not mean Test262 was run). Every check
ran alone in a foreground scope with MemoryMax=24G, MemorySwapMax=0 and timeout.
No Test262 selection, new integration-test binary, stash, push, systemd signal
or main merge was used. The original blocked merge remains untouched.

| Check | Result | Wall time |
| --- | --- | ---: |
| `test --test js_regressions` | 896 unoptimized scripts passed, zero failures | 430.4 s |
| `test --lib` | 605 passed, 31 ignored | 226.1 s including build |
| `test --test cli` | 27 passed | 68.2 s including build |
| Interpreter corpus, threshold 2, CHECK_ENCODE=1 | 1,792 cases, zero failures; 132,093 interpreter entries, 9,572 compilations | 949.6 s |
| Interpreter corpus, threshold inf, CHECK_ENCODE=1 | 1,792 cases, zero failures; 26,805,494 interpreter entries, zero compilations | 130.1 s including build |
| `scripts/agents.py check --path .` | passed | 0.1 s |

The pre-review full shipping/unoptimized JS run passed 1,790 variants. The
final corpus runs above include all 1,792 cases. A final normal Intl selection
in both compiler variants and the feature/cost checks are reported below.
Validation wall times include different cache/build states and are not a
controlled before/after throughput comparison.

The baseline for presence and the performance gate was built before this
round's edits from origin/main,
`f3e4ee389df1b3709aeca91a75ebc2c696cab7d5`, in an isolated baseline
worktree. Per-part size and number-path comparisons use this round's branch
point, `756a8bd8801ac70bdd069fd7fb9919af74f12107`, controlling the build
path, profile and feature set in a separate cost worktree.

The first stricter gate run passed instruction counts, compilation, sizes,
page faults and peak-memory limits. Raytrace's wall score was 5.3% lower,
against the requested 5% limit, while its instructions were slightly lower.
That failed run is preserved in
[`gate-initial-results.json`](../bench/intl/parts/gate-initial-results.json).
The later alternating repetition is reported separately. No gate budgets or
runner code were changed.


## Data and code sizes

All sizes are bytes, measured with the pinned agent build profile. The staged
binary deltas isolate the implementation commits before the final shared
protocol and optimization review; those shared costs are listed separately.
The read-only data totals include the 756-byte newly referenced baked script
metadata and 1,158 generated alias bytes, not just `intl-data.bin`.

| Part | Default added data | All-locales added data | Default staged binary delta | All-locales staged binary delta |
| --- | ---: | ---: | ---: | ---: |
| Locale, including final aliases | 27,050 | 27,566 | 165,264 | 166,736 |
| supportedValuesOf | 657 | 657 | 18,088 | 17,064 |
| DisplayNames | 53,722 | 166,050 | 84,368 | 196,616 |
| Segmenter | 0 | 0 | 29,728 | 29,632 |
| DurationFormat | 0 | 0 | 22,016 | 21,960 |
| **Total data** | **81,429** | **194,273** | | |

No option to remove display-name types was needed: the default total is below
200 KiB. Existing display-name and segmentation markers account for most of
these features without adding another copy. Segmenter dictionaries remain an
independent existing feature; no other new feature is required. Pure Rust is
used throughout. The CLDR supplement is generated from the pinned source
and SHA-256 recorded above; Unicode License V3 permits carrying the generated
data, with the existing `crates/intl-host/data/UNICODE-LICENSE.txt` notice.

The first rebuilt size-optimized Wasm engine regressed numeric formatting
instructions by about 9%. Replacing only that guest with the old guest restored
the old counts, isolating this from the JavaScript constructor layer. The lazy
Intl guest now uses release opt-level=3 instead of z. Its size grows from
530,734 to 760,467 bytes; this adds no locale payload and is paid only by
programs that reach Intl. The release setting is recorded in the guest Cargo
manifest, so ordinary regeneration reproduces the measured choice.

## Repeated constructor sweep

The unchanged 375-record other-constructor sweep now agrees on **208** records,
up from **94**; differing records fall from **281 to 167**. All Locale,
DisplayNames, Segmenter and DurationFormat records in that sweep agree. The
remaining differences are DateTimeFormat (108), PluralRules (40), Collator
(14), and supportedValuesOf (5). They include existing formatting/option gaps,
the explicitly retained current-spec PluralRules fields, locale-set choices,
and catalogue membership. This sweep is an option probe, not a claim that
all possible inputs to the new APIs agree with Node. The separately documented
current-spec and CLDR disagreements above remain intentional.

[`sweep-results.json`](../bench/intl/parts/sweep-results.json) retains both
complete JSON strings for every differing record. The exact-output regressions
use agreeing cases, including all default-set locales exercised by their APIs.
The extra duration matrix retains its 18 documented edition differences.

## Remaining allocation costs

Locale information and supported-value catalogues return fresh arrays as the
specification requires; only their immutable templates are cached. DisplayNames
retains bounded resolved maps and small result caches, rather than a process-wide
cache of arbitrary requested strings. DurationFormat reuses its ten private
number-formatter slots and list configuration; each call still normalizes ten
input fields and assembles the requested output.

Segmenter retains the original UTF-16 input and one boundary/status array per
Segments object. The current Intl text ABI temporarily serializes boundaries as
ASCII indices, then parses them once into that array. This is linear copying
and temporary string/array allocation on first iteration, not on each next() or
containing() call. A packed boundary-result ABI could remove that temporary
representation; it is a remaining cost, not evidence of reduced resident memory.
Results and substring values remain ordinary independently observable JS values.
The shared ABI text buffers shrink after a smaller request when capacity exceeds
64 Ki UTF-16 units; a final large request can retain that scratch capacity until
the next request. No arbitrary input is retained in a shared segmentation cache.

The formatter Wasm guest remains the single shared engine selected by the
existing Intl design. Its code/native-cache initialization is a shared first-use
cost whenever an operation needs that guest, even if only one formatter family
is used. Constructor source factories and data payload decoding are lazy per
part; this does not imply a separate native-code module per part. First-use
memory measurements therefore include shared engine/code/GC arenas and must
not be summed across the rows as if they were independent retained payloads.


## Final measured costs

Measurements use the final runtime-code revision `7a828c95`; later commits only
record documentation, probes and results. Raw samples are in `bench/intl/parts/`.
All probes ran alone under the required foreground scope, timeout and memory
limits. Instruction samples pin CPU 2. Native-code caches are warmed before
sampling, while each measured process starts with fresh formatter/data state.
The cost binaries use default Cargo features (including jemalloc), adding only
`intl-all-locales` for the all-locales column. The separate no-default-features
smoke validates that feature set; embedder/allocator memory can differ.
These are first calls in a fresh process with warm native-code caches, not
measurements of compiling an uncached Wasmtime engine.

| Locale set | Final data | Added data | Final host binary | Added host binary |
| --- | ---: | ---: | ---: | ---: |
| default | 6,348,920 | 81,429 | 131,194,728 | 790,040 |
| all | 16,032,004 | 194,273 | 140,895,464 | 904,608 |

Final shared protocol/cache/validation changes plus the speed-optimized guest add
470,576 bytes (default), 472,600 bytes (all) beyond the staged DurationFormat row above.
These shared deltas cannot be uniquely assigned to one constructor after LTO.

| First-use probe | Median RssAnon increase, default KiB | All-locales KiB |
| --- | ---: | ---: |
| Locale, week info | 1652 | 1644 |
| Locale, all seven information methods | 1832 | 1824 |
| supportedValuesOf, currency | 1272 | 1268 |
| supportedValuesOf, all six keys | 1776 | 1772 |
| DisplayNames, language | 1396 | 1400 |
| Segmenter, grapheme | 1444 | 1444 |
| Segmenter, word (no dictionaries) | 1476 | 1468 |
| Segmenter, sentence | 1444 | 1448 |
| DurationFormat, long | 1700 | 1688 |
| DurationFormat, digital | 1700 | 1692 |

Five exact-child-PID `/proc/PID/status` samples per probe measure RssAnon before
and after the first use, keeping the result/formatter alive through an async
wait. No whole-process RSS substitution is used. These numbers include GC and
allocator capacity, temporary compilation residue and shared engine initialization;
they are not a live-payload-size measurement or additive per-constructor charges.

Instruction counts below are **millions**, written **default / all-locales**.
First touch subtracts an empty control from construction plus one operation.
First method subtracts the constructed zero-call case from one call; the
thousandth subtracts 999 from 1000. Warm steady state subtracts 1000 from
10000 and divides by 9000. Each count is a median of five samples.

| Part | First touch | First method | Thousandth | Warm steady / call |
| --- | ---: | ---: | ---: | ---: |
| locale | 26.47137 / 26.45685 | 0.67560 / 0.65108 | 263.14778 / 263.19159 | 0.01046 / 0.01046 |
| values | 16.52428 / 16.51979 | 16.41860 / 16.42476 | 0.01168 / 0.02018 | 0.03093 / 0.03093 |
| displayNames | 20.14599 / 20.15336 | 0.98913 / 0.99268 | 0.05928 / 0.05175 | 0.02938 / 0.02945 |
| grapheme | 20.49877 / 20.50635 | 1.01203 / 1.01994 | 0.20743 / 0.22268 | 0.13386 / 0.13753 |
| word | 20.55655 / 20.55472 | 1.10696 / 1.09561 | 0.33836 / 0.27905 | 0.16827 / 0.17203 |
| sentence | 20.39399 / 20.38530 | 0.94592 / 0.92849 | 0.00569 / 0.05568 | 0.08872 / 0.08869 |
| duration | 28.40986 / 28.42062 | 2.34768 / 2.35888 | 0.47631 / 0.33162 | 0.33156 / 0.33286 |
| digital | 28.04635 / 28.05797 | 1.99389 / 1.99353 | 0.25355 / 0.80351 | 0.25468 / 0.25779 |

The Locale thousandth-call spike is tiering compilation, not repeated locale
data loading. Small isolated paired differences can be dominated by the
noise of subtracting two whole-process samples.
The warm 9000-call interval gives the useful recurring-cost estimate. Every
raw sample remains available for that distinction.

| Existing path | Before instructions/call, default / all | After | Change |
| --- | ---: | ---: | ---: |
| decimal | 30,910.3 / 30,911.4 | 27,490.2 / 27,491.3 | -11.06% / -11.06% |
| percent | 31,605.3 / 31,606.6 | 28,143.4 / 28,142.6 | -10.95% / -10.96% |
| currency | 48,422.2 / 48,421.3 | 41,742.3 / 41,744.4 | -13.80% / -13.79% |

These compare the same pinned compiler/profile/features against the branch
point in the cost worktree. Three samples are taken for each call count. The
first and thousandth number-format calls are preserved in the corresponding
`numbers-before-*.json` and `numbers-after-*.json` files as well.

Presence uses 15 alternating candidate/reference repetitions against the
pre-change origin/main binary, pinned to CPU 2, with identical output. The
median instruction changes are **-0.05899% for empty**, **-0.08426% for page**.
The requested maximum increase is 0.05%.


## Cold-code and tiering controls

The warm-native-cache tables do not hide an uncached-engine cost. A separate
three-pair control warms the runtime/program cache in its own temporary cache
directory, then removes only that directory's Intl guest native-code file
before each cold sample. It immediately repeats the identical program with
the newly written guest file present. This isolates native guest compilation
plus cache publication from ordinary process startup and formatting.

The median cold-minus-warm excess is **8,462,776,585 instructions before** and
**10,360,919,185 after** (**+22.43%**). This is a remaining
fixed regression on an Intl native-code cache miss; the steady-state numeric
improvements above do not mean that the entire uncached first use is faster.
The single-guest design compiles the new formatter code on that miss even
for a number-only workload. It is reused across formatter objects and cached
across processes for the same build/engine/guest identity. A separate cold
module for the new parts, or component-specific guest exports plus pruning,
would avoid that number-only miss cost; that architecture change is not
implemented in this round. The guest/data split and unused-payload laziness
are preserved, but native code is still shared.

The separate infinite-threshold Locale control confirms the thousandth-call
tiering spike: the paired thousandth becomes 8,948 instructions, rather than 263 million, and its warm
interval is 9,270.4 instructions/call. No tiering policy was
changed to improve a benchmark. This evidence suggests a follow-up to the
compiler's policy for tiny internal factory/helper functions: compiling these
particular helpers pays substantial fixed cost without improving this probe's
steady interval. It requires broader compiler work, rather than another locale
data cache. Raw samples are in `locale-instructions-inf.json` and
`cold-engine-results.json`; both controls use the same foreground limits.

## Final check results

| Check | Result |
| --- | --- |
| Full JS regressions | 896 passed, zero failures (unoptimized) |
| Final Intl selection | 58 passed, zero failures (shipping and unoptimized) |
| Library | 605 passed, 31 ignored |
| CLI | 27 passed |
| Interpreter corpus, threshold 2 + CHECK_ENCODE | 1,792 cases, zero failures |
| Interpreter corpus, threshold inf + CHECK_ENCODE | 1,792 cases, zero failures |
| Agents check | passed |
| `default-features = false` | build and all 15 new CLI fixtures passed |
| `intl-segmenter-dictionaries` | build, all 15 fixtures, and Node-exact Thai/Japanese/Chinese words passed |
| Offline data/guest reproducibility | all three generated files and checked-in guest reproduced byte for byte |
| Strict performance gate, final binary | passed, ten alternating repetitions |

The final gate uses 5% score, 15% compile, and 2% output-size limits. Its worst
Zoo score change is -0.66% (Raytrace), largest compile-time increase +5.65%,
and largest output growth +509 bytes (+0.049%, minimal). Runtime instruction
changes range from -0.00692% to +0.00688%. Fault, memory and append-scaling
checks also pass. Both the earlier failed result and this final passing result
are retained, including each binary's SHA-256. The final result is in
[`gate-results.json`](../bench/intl/parts/gate-results.json).

[`checks-results.json`](../bench/intl/parts/checks-results.json) records commands,
exit statuses and elapsed times. No main merge or push was performed.
The original number-style document and its blocked-merge footer are unchanged.


The feature-smoke driver is checked in as `bench/intl/parts/smoke.py`; run it
against the CLI produced by each feature build. The optional dictionary probe
is `bench/intl/parts/dictionaries-smoke.py`. To regenerate data offline, pass
`--archive ARCHIVE --output TEMP/number-supplement.bin --parts-output
TEMP/parts-supplement.bin --aliases-output TEMP/locale-aliases.txt` to
`scripts/generate-intl-number-data.py` and compare the three outputs with
`crates/intl-host/data/`. The archive SHA-256 is verified by the generator.


---

Raw evidence files over 30 KiB that this note links to are not on `main`. They are on branch `agent/intl-parts` at commit `56ff994e`.
