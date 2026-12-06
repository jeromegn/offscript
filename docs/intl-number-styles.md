# NumberFormat currency and unit styles

Work based on c5519b19402fd2cedcf8bf0bc4552ef942101d23. Node reference:
24.16.0 (ICU 78.3, CLDR 48.0), `/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node`.
The sweep scripts are in `bench/intl/number-styles/`. No Test262 run is part
of this work.

## Implemented style path

`format`, `formatToParts`, Number/BigInt `toLocaleString`, constructor
validation and `resolvedOptions` support currency displays symbol,
narrowSymbol, code and name, accounting patterns, CLDR default fraction
digits and the existing ECMA-402 rounding pipeline. Currency names select
plural forms using the rounded value, including its visible fraction digits.
The name display uses standard signs even when currencySign is accounting.
Unknown well-formed currency codes fall back to the ISO code.

The 30 simple units in the area, duration, length, mass and volume categories use
ICU4X's CLDR plural patterns for short, narrow and long displays. The host
searches all three unit partitions at each locale before locale fallback:
core/extended/outlier reflect locale preferences, and searching a partition
all the way to root first can select a root symbol over a localized name.
Bidi controls adjoining signs become literal parts.

The implementation reads ICU4X data markers, with no locale strings in
source. It deliberately uses the resolved ECMA-402 rounding pipeline before
pattern application: ICU4X's currency formatter rounds again to currency
precision, overriding explicit digit options.

## Data unavailable in the pinned ICU4X release

`icu_experimental 0.6.0` exposes UnitsNames{Area,Duration,Length,Mass,Volume}
{Core,Extended,Outlier}V1 and UnitsEssentialsV1. It exposes no unit-name marker
for digital units (bit, byte and their sanctioned multiples), temperature
(celsius/fahrenheit), angle (degree), or unit-percent. These valid units
throw RangeError on formatting with a specific missing-data message.

The unit-name markers contain plural SinglePlaceholderPatterns, with no
perUnitPattern, compound unit names, or denominator grammatical cases.
UnitsEssentialsV1 has only generic per/times/prefix patterns, insufficient
to reproduce e.g. en short kilometer-per-hour (standalone hour is `hr`,
denominator is `h`). Compounds currently throw a specific RangeError rather
than silently manufacturing a wrong denominator. Constructor validation
still accepts every sanctioned simple unit and exactly one `-per-` pair,
and rejects unsanctioned units with RangeError. Missing required currency
or unit is TypeError; malformed currency codes are RangeError even when
another style is selected.

These are explicit implementation limits, not full ECMA-402 conformance.
No new Cargo feature or native dependency is required, including with
`default-features = false`. `intl-all-locales` continues to select the host's
larger locale set.

## Data version disagreements

Do not replace CLDR data with Node-specific strings. Current observed
examples (Node 24.16.0 versus the pinned ICU4X data):

| Options / value | Node | ICU4X |
| --- | --- | --- |
| pl, USD symbol, 1 | `1,00 USD` | `1,00 US$` |
| fr, JPY symbol, 1 | `1 JPY` | `1 JP¥` |

The exact-output regression selects agreement cases, including code display
for fr/JPY. An initial 184-case, eight-locale style/parts sweep agreed in
182 cases, with the remaining two both pl/USD symbol (standard/accounting).

## Cost model

The existing host blob already carries all the markers used here. No new
style payload is loaded or decoded by decimal-only programs. Currency and
unit pattern construction happens on first formatting use. A 32-entry
engine cache holds per-object style entries (identity plus locale/options,
so realms cannot alias incompatible entries). After eviction, the JS slots
recreate an entry. Each entry caches its sign and currency patterns; plural
variants resolve lazily in a cache bounded to 16 templates. Payload caching
retains the existing bounds of 64 requests / 1 MiB. The host blob is borrowed
static memory. No unbounded formatter roots are added.

Measurements and final check results are recorded below. The scripts retain raw repeat samples in the task logs.

## Ranges

The pinned release has plural-range data, but no **number range pattern**
marker. Date-time range glue is not numeric range data: separators and
collapse rules differ. Currency/unit `formatRange` and `formatRangeToParts`
therefore throw `RangeError: ICU4X has no number range formatting patterns`
after JS has performed the required argument conversions and validation.
Missing endpoints still throw TypeError, and NaN endpoints RangeError, in
the specified order. The existing decimal/percent range implementation is
unchanged and remains an uncollapsed fallback; it is not fully localized.
No new range implementation or full range-conformance claim is made here.

## NumberFormat option sweep

`bench/intl/number-styles/sweep.js` exercises 462 combinations across en-US,
fr, de, pl, ar-EG, hi and ja, comparing resolvedOptions, eight formatted
values and parts against Node. It is a quick matrix, not exhaustive
conformance testing. The sweep includes infinities and NaN, so an Arabic
NaN difference makes an otherwise matching rounding row differ.

| Surface | Finding / action |
| --- | --- |
| style / currency displays / currencySign | Implemented from currency markers; CLDR precision defaults and explicit fraction/significant rounding covered by exact regressions. Symbol data can differ from Node; examples above. |
| unit / unitDisplay | All sanctioned identifiers validate, with one `-per-` delimiter. All three lengths and plural-sensitive formatting work in the five supplied categories. Missing categories and compounds explicitly throw on format. |
| notation standard | Existing decimal finite outputs match the matrix. |
| compact / compactDisplay short,long | Already implemented; finite decimal outputs/parts match this matrix, including carry into the next compact magnitude. Currency/unit use the same scaling; plural selection now includes the compact exponent. |
| scientific / engineering | Numeric rounding/scaling works; percent exponent placement fixed. Exponent separator is still `E`, including locales such as ar-EG whose localized exponent separator is absent from DecimalSymbolsV1. Large exponents now use a lazily constructed, cached formatter with grouping disabled; bidi controls adjoining exponent signs remain literal parts. |
| signDisplay auto,never,always,exceptZero,negative | Finite values and infinities match the selected cases; accounting applies after sign display. Bidi controls in parts fixed. |
| useGrouping boolean,auto,always,min2,string true,false | String booleans retain the specified default. ICU4X Always was equivalent to Auto in locales with minimum grouping 2; override that minimum in a borrowing provider adaptor. pl 1234 now groups when always is requested. |
| minimumIntegerDigits / fraction / significant digits | Existing pipeline; currency defaults 0/2/3/4 and explicit overrides covered. |
| roundingIncrement / roundingMode / roundingPriority / trailingZeroDisplay | All nine modes, all sanctioned increments, both priorities and stripping tested. No finite rounding mismatch in this matrix. Invalid increments and incompatible options throw. |
| numberingSystem | latn, thai, hanidec and fallback/invalid cases tested. ICU4X does not carry en/fr/de/etc + arab symbols: digits change but separators/signs fall back to the locale default, unlike Node. No hard-coded cross-locale substitution added. |
| percent | Fixed numeric parts, explicit signs, specials, and applying percent affixes **after** compact/scientific/engineering notation. ar-EG + arab percent patterns are absent from PercentEssentialsV1; ICU4X falls back to a latin-percent pattern (LRM and `%`), while Node uses ALM and `٪`. Explicit latn matches and is regressed. |
| compact percent parts | Node labels the percent as `unit` in compact notation; the engine retains ECMA-402's `percentSign`. Node also uses ordinary spaces before compact percent in fr/de versus the pinned CLDR pattern's NBSP. Do not copy these Node-specific outputs into locale data. |
| NaN / infinity | Infinity is `∞`. Localized NaN data is absent from DecimalSymbolsV1, so the existing `NaN` fallback remains (ar-EG Node: `ليس رقمًا`). |
| ranges | Currency/unit explicitly report missing numeric-range patterns; decimal/percent retain the pre-existing uncollapsed fallback, including its limitations. |

After these fixes the 462-row probe has 74 differing rows, down from 94.
Most are the repeated localized-NaN gap, followed by the numbering-system
and compact-percent data/parts differences described above. Do not interpret
row agreement as exhaustive coverage of an option.

## Other Intl option surfaces (report only)

`other-options.js` compares 375 records in four locales (en-US/fr/ar-EG/ja),
including option resolution and representative output. No broad changes to
these constructors are included.

| API | Sweep result and remaining gaps |
| --- | --- |
| DateTimeFormat | All dateStyle/timeStyle lengths, eight calendars including fallback, four hourCycles, six timeZoneName forms, components, hour12 precedence, basic matcher and numberingSystem exercised. 112 differing records: ranges never collapse and use fixed glue; some field selections resolve nearby ICU4X skeletons; lone dayPeriod and minute fields have limitations; resolved option/output precision and CLDR spacing differ. See docs/intl.md's DateTimeFormat limitations. |
| PluralRules | Cardinal/ordinal, visible fractions, significant digits and rounding checked. Numeric selections in the matrix agree. All 40 records differ in resolvedOptions: engine additionally exposes nonstandard `notation`; en-US reports en-US while Node reports en. Existing compact-notation extension retained to avoid changing unrelated API behavior. |
| RelativeTimeFormat | All three styles, always/auto and explicit latn tested: all 24 records agree. This does not test every unit or locale. |
| ListFormat | All three types and all three lengths tested: all 36 records agree. |
| Collator | usage, all sensitivities, ignorePunctuation, numeric, caseFirst and collation tested; 14/44 differing records. Explicit collation locale reporting/fallback differs and some locale-sensitive orderings differ; no full tailoring claim. |
| Segmenter | Constructor absent: TypeError for all three granularities (12 records). Data already carried by the host does not imply a JS implementation. |
| DisplayNames | Constructor absent: TypeError (72 records, all types/lengths). |
| Locale | Constructor absent: TypeError (8 records, language/script/region and keyword overrides). |
| DurationFormat | Constructor absent: TypeError (16 records, long/short/narrow/digital). |
| Intl.supportedValuesOf | Function absent: TypeError for all six keys and invalid key (7 records; invalid key should be RangeError once implemented). |

References: [ECMA-402 NumberFormat](https://tc39.es/ecma402/#numberformat-objects)
and [CLDR number patterns](https://unicode.org/reports/tr35/tr35-numbers.html).

## Measurements

Measurements use the wrapper's `test262` Cargo profile (optimized, debug
assertions enabled), on this host, against a c5519b19 baseline built before
editing. Both native pairs use the normal CLI default features; the
no-default-features build is checked separately. These are not release
binary size or embedder allocator measurements. The all-locale
baseline was rebuilt from the same pinned source and features; candidate
sources were restored before proceeding. `results.json` alongside the
benchmark scripts keeps raw repeats and byte counts. The Intl-only
measurements used `76d893c2`. Final merged-head
measurements use `b83d2c6f`, including origin/main `7e17caf2`.
The Intl-only native binary increases were 50,504 / 50,264 bytes; the
final comparison below also includes the incoming field-cache fix.

| Bytes | Default locale set (171 available tags) | All locales (450 tags) |
| --- | ---: | ---: |
| Existing data blob | 6,128,352 | 15,396,842 |
| Data added | **0** | **0** |
| Native baseline binary | 130,134,008 | 139,418,224 |
| Native candidate binary | 130,187,240 | 139,471,152 |
| Native binary added | **53,232** | **52,928** |

Before/after data blobs have identical SHA-256 hashes for each locale set.
The guest engine grows from 345,961 to 391,819 bytes (+45,858), carrying
code and immutable metadata, with no baked locale payloads.

`memory.py` reads **RssAnon**, five fresh processes per configuration, after
formatting temporaries have returned and during an asynchronous pause. All
formatter objects remain reachable. These numbers include allocator retained
capacity, guest linear-memory page residency and request/cache bookkeeping;
they do not equate allocation counts with live payload bytes. No GC or
allocator purge is forced. In the staged decimal → currency → unit run:

| Median RssAnon bytes | Default | All |
| --- | ---: | ---: |
| Before Intl | 4,976,640 | 4,976,640 |
| After first decimal | 5,070,848 | 5,074,944 |
| After first currency | 5,091,328 | 5,095,424 |
| After first unit | 5,099,520 | 5,103,616 |
| Currency increment after decimal | **20,480** | **20,480** |
| Unit increment after currency | **8,192** | **8,192** |

Independent first-style processes measured a median **94,208 bytes (92 KiB)**
RssAnon increase from pre-Intl to the first currency format, and the same
92 KiB for first unit, for both locale sets. This includes common Intl
initialization. The currency run includes the precision singleton requested
by its constructor. Raw per-process values and deltas are retained in
`results.json`. Do not infer individual payload sizes from page residency:
older driver/code layouts measured different incremental page counts, even
when the carried blob was identical.

`measure.py` uses `perf stat -e instructions:u`, pinned to CPU 2, with three
repeats of each count after warming source/native-code caches. The formatter
is constructed before the loop; currency precision-data construction cost
is therefore outside these format-call instruction differences, while the
RssAnon runs include it. First format is median(1)−median(0), and
thousandth is median(1000)−median(999), so these include loop overhead and
process-subtraction noise. Native compilation is excluded from these
operation counts. A longer differential, (10000−1000)/9000, gives a more
stable cost per repeated call. The requested individual thousandth estimates
vary by roughly 10–20K instructions; raw repeats retain that uncertainty.

| Operation | First format, default / all | Thousandth estimate, default / all | Repeated cost/call, default / all |
| --- | ---: | ---: | ---: |
| Currency USD | 150,479 / 162,209 | 50,039 / 53,954 | 48,453 / 48,453 |
| Unit kilometer | 146,132 / 142,136 | 48,482 / 46,440 | 49,647 / 49,647 |
| Decimal | 72,668 / 77,928 | 32,475 / 35,975 | 31,045 / 31,043 |
| Percent | 111,063 / 121,412 | 33,495 / 33,333 | 31,773 / 31,773 |

The equivalent default-set baseline repeated decimal cost was 43,203
instructions/call; percent was 39,315. Candidate costs are **28.1% lower for
decimal** and **19.2% lower for percent**. The all-locale baseline was
43,203 / 39,316 instructions per decimal/percent call, respectively, also
giving 28.1% / 19.2% reductions. Finite scalar standard output now
writes directly, avoiding annotation collectors, parts strings and vectors.
The general typed path remains for parts, other notations and styles.
Other recurring allocations removed: the formatter lookup key on a hit,
the temporary plus-filtered decimal string when no plus is present, and the
single-value intermediate source-column vector. Percent pattern resolution
and name/unit plural-template resolution are cached, not repeated per call.

Remaining costs: each JS call marshals options and UTF-16 text through the
engine ABI, re-parses locale/options and decimal input, and resolves the
bounded formatter cache. These remaining code-path costs have not been
separately attributed by a profile.
Currency/unit formatting still materializes typed parts even for scalar
output. The guest linear memory keeps its high-water size after very large
inputs; bounded payload/formatter caches do not eliminate that capacity.
First Intl use can compile/load the enlarged engine; that fixed code cost is
separate from lazy style-data loading and the warmed operation counts above.


A further 336-record style × notation × display probe (`style-options.js`)
initially differed in 156 records. The following additional fixes reduce
that to 40: currency defaults use ISO fraction digits only in standard
notation (otherwise 0–3 before explicit digit options); compact symbols,
narrow symbols and codes use short compact patterns even with
compactDisplay long; compact exponents use standard currency signs, with
accounting retained below the compact threshold; scientific/engineering
unit and currency-name plurals use the full rounded value. The extra
regression exercises these interactions and explicit fraction defaults for
JPY/USD/KWD/CLF. Plural operands are no longer computed for symbol/code
currency displays.

The remaining 40 records are Polish USD symbol data (8), the missing Arabic
scientific exponent separator (28), and Arabic compact unit forms (4).
For example, ar-EG long meter at 1234 with compact notation is
`١٫٢ ألف مترًا` in Node and `١٫٢ ألف متر` from the pinned unit marker. These
are recorded as data/output disagreements; no locale strings or grammatical
case rewrites are added to source.


CurrencyDigits now reads the pinned `CurrencyFractionsV1` singleton rather
than the old ISO-only JS table. The singleton is loaded and decoded once,
only when standard-currency construction needs its precision defaults;
this is required even for `resolvedOptions` without a format call. Its
358-byte serialized payload is shared through a zero-copy payload for
the engine lifetime. A per-realm scalar cache is cleared at 32 currency
codes. Decimal and unit constructors never request it; nonstandard currency
notation uses its specified 0–3 defaults without requesting it. Cash rounding
is not applied. All 162 Node-supported codes plus four historic codes were
compared for default fraction digits and agreed. The new regression also
covers the 21 codes that differed from the removed table.


A 500-digit BigInt ending in 90 has another observed output disagreement:
for ar-EG short meter, Node's unit part is `متر`, while the pinned ICU4X
plural rules select `مترًا`. The large-parts regression uses a value ending
in 00 for that locale/unit combination, where both agree. No special case
for Node's large-integer plural behavior is added to the engine.


## Large grouped values

The final performance audit found that `Collector::innermost` was scanning
all annotations at every character. A grouped integer with N digits has
O(N) group annotations, so this made parts extraction O(N²), including the
new currency/unit scalar path. Outputs with at most 16 annotations keep the
existing path. Larger outputs sort the nested decimal intervals and sweep
their boundaries with a stack, preserving equal-span/innermost priority.
The temporary index vector reserves four bytes per annotation in Wasm32;
the active stack tracks nesting depth. Both are released after extraction,
with no added cache roots. This trades bounded temporary metadata for lower
instruction count, not a claimed resident-memory reduction.

`large-parts.py` compares the exact same currency `formatToParts(BigInt)`
workload against the saved binary from immediately before the sweep, with
three alternating `perf stat` repeats and zero-call subtraction. This
isolated comparison predates the final origin/main merge:

| Input digits | Before instructions/call | After | Reduction |
| --- | ---: | ---: | ---: |
| 500 | 20,461,185 | 7,273,915 | 64.4% |
| 5,000 | 1,432,544,946 | 113,850,316 | 92.1% |

The remaining end-to-end cost grows 15.7× for 10× the digits; this includes
BigInt-to-decimal conversion and the JS parts bridge. The bridge currently
encodes fields into a string, splits them again and constructs records and
property descriptors. A future bulk-parts ABI should be evaluated with a
profile separating those costs, rather than assuming the entire operation
is now linear. Exact-output regressions cover 500-digit grouped values in
en-US, hi and ar-EG, signs, fractions and all three formatting styles.


The scientific-exponent audit also exposed an input-conversion gap:
overflowing numeric strings such as `1e2000` must become infinity. This is
now checked before handing a validated decimal string to the engine. Exact
finite strings and underflow retain their mathematical value; BigInt takes
its independent exact path. The regression covers decimal/currency/unit,
standard/scientific, negative accounting infinity and parts.

A separate 146-record bounds/coercion probe (`option-bounds.js`) agrees with
Node throughout, covering digit bounds, option types, BigInt/Symbol
coercion and localeMatcher. The numeric-string probe also found preserved
leading integer zeroes; parsing now removes that input magnitude padding
before the formatter applies minimumIntegerDigits, without copying digits.

## Final validation

All required builds and suite checks ran sequentially in foreground scopes with
`MemoryMax=24G`, `MemorySwapMax=0`, and an outer `timeout`. Builds and Rust
tests used `scripts/agent-cargo.sh`; no Test262 runner was invoked. Logs
are in `target/intl-styles-logs/` in this worktree. The final merged implementation includes origin/main `7e17caf2`
(field-cache realm/site fixes) as well as the Intl work. Validation below
is rerun on that merged implementation before handoff.

| Check | Result | Timeout |
| --- | --- | ---: |
| `test --test js_regressions`, `OFFSCRIPT_JS_VARIANTS=default,unoptimized` | 1,752 passed, zero failed | 2,400 s |
| `test --lib` | 602 passed, zero failed, 32 ignored | 1,800 s |
| `test --test cli` | 27 passed, zero failed | 1,800 s |
| `test --lib -- tier0_js_corpus --ignored --nocapture`, threshold 2 + encode check | 1,752 cases; 131,561 interpreter entries; 9,330 compilations; zero failures | 3,000 s |
| Same corpus, threshold inf + encode check | 1,752 cases; 26,701,817 interpreter entries; zero compilations/failures | 3,000 s |
| `scripts/agents.py check --path .` | Passed | 180 s |
| Performance gate against saved c5519b19 binary, score budget 5%, compile budget 15%, output budget 2% | All 54 checks passed | 3,600 s |
| CLI build with `--no-default-features` | Passed; Node-exact smoke includes unit, currency and BigInt currency | 1,800 s |
| Default and `--features intl-all-locales` CLI builds | Passed; both used for size, memory and instruction measurements | 1,800 s each |

The merged-head gate's worst Zoo score change was −1.30%; the largest
compile-time increase (including minimal) was +5.26%; the largest Zoo
instruction increase was +0.432%. Emitted Wasm grew by 39–41 bytes, at
most 0.00375%. The raw gate
record is `bench/intl/number-styles/perf-gate-results.json`. No budgets were
relaxed. Both the Intl-only and merged-head gates passed on their first
attempts.

The final quick replay is retained in `sweep-results.json`: style probe
182/184 records agree, NumberFormat option sweep 388/462, style/notation
296/336, bounds/coercion 146/146, other constructors 94/375. The differences
are the documented implementation/data gaps; this replay does not claim
full conformance. The default-features-disabled smoke returned `1 km`,
`$1.00`, and the Node-exact de/EUR formatting of a 20-digit BigInt.

The next data work requires unit-name markers for the missing categories,
denominator/per-unit grammatical patterns, and numeric range patterns.
The existing markers' schemas cannot supply those distinctions. Adding
locale switches or reusing date-time range glue would conceal that missing
data rather than implement the requested behavior.

The required `git fetch origin && git merge origin/main` brought in
`7e17caf2` without conflicts (merge `b83d2c6f`). All required suites, both
corpus settings and the gate above were rerun successfully after that
merge. The final cost table also measures the merged implementation.
Report-only commits after it do not change runtime source. No branch was
pushed.

## CLDR supplement round (agent/intl-units)

The earlier sections describe the first landing at `025d06de`. This round
keeps ICU4X 2.3 / icu_experimental 0.6. The crates.io registry on 2026-11-16
reports stable components 2.4.0 and experimental 0.7.0 (published October
22). Inspection of those release sources still finds only area, duration,
length, mass and volume unit-name markers; UnitsDisplayNames remains a
plural map of SinglePlaceholderPatterns, without perUnitPattern. The
DecimalSymbolsV1 schema still has signs, separators and numbering-system
identifier, without NaN, exponent or number-range fields. An upgrade
therefore cannot supply this task's missing fields and would unnecessarily
change other constructors' data.

The source provider 2.4.0's private CLDR structs discard perUnitPattern,
NaN/exponent and miscellaneous number-range patterns. The supplement is
therefore generated directly from the **CLDR JSON 48.2.1** release matching
the version recorded by both carried ICU4X data crates:

- Archive: https://github.com/unicode-org/cldr-json/releases/download/48.2.1/cldr-48.2.1-json-full.zip
- SHA-256: `6435a529c9be2f9cbc57ba9d0e577c9c4aca90c109bb7156a4f057dfaf2a626f`
- Generator: `scripts/generate-intl-number-data.py`. Run with `--fetch` to
  populate the external archive cache, then without that flag for offline
  regeneration; `--archive` selects an existing verified archive. Ordinary
  Cargo builds never fetch or parse a CLDR tree.
- Checked-in data: `crates/intl-host/data/number-supplement.bin`, containing
  only selected unit, per-unit, compound, range and numeric-symbol fields.
- Licence: Unicode License V3; the archive's notice is retained as
  `crates/intl-host/data/UNICODE-LICENSE.txt`. It permits copying, modifying
  and distributing these data with its notice, so the repository may carry
  the generated subset. No third-party implementation source is copied.

The generator removes records identical to their CLDR fallback parent and
deduplicates record bytes and strings within each record. The host imports
only its selected languages into the existing immutable provider blob.
Private versioned marker IDs occupy `0x46534e01` onward; a build assertion
rejects collisions with ICU markers. Only individual first-used records
cross to Wasm. Buffers share the existing 64-entry / 1 MiB provider cache;
style entries remain bounded at 32 objects with 16 resolved templates each.
The final supplement carries only NaN/exponent symbols and the range
pattern, approximation sign and plural matrix; existing decimal/group/sign
symbols remain in ICU's typed marker. Removing unused fields saves 3,876
default / 9,086 all-locale bytes. Record loading validates UTF-8 and offsets once; repeated access borrows
validated slices without maps or string decoding. Other constructors retain their data versions and host feature requirements.
The shared guest module's fixed export-feature/code cost, reported below,
also applies to programs reaching those Intl APIs.

The first slice enables all fifteen previously missing simple identifiers.
The 317-record exact-Node regression covers all three displays in en-US,
fr, de, ru, ar-EG, ja and hi, negative values/zero, parts, and Number/BigInt
locale formatting; both compiler variants pass. Short/narrow percent units
use CLDR's numeric percent pattern without percent scaling, including its
localized spacing and bidi controls. Long percent uses unit-name data.
The initial actual default blob increment is 140,821 bytes, below 150 KiB.

Compound units now use precomposed names where CLDR supplies them; otherwise
they interpolate the numerator pattern into the denominator's perUnitPattern.
Without that dedicated form, they use the generic per pattern with the
denominator's singular name. For example, standalone en short hour is `hr`,
but its per-unit denominator is `h`; meter-per-acre instead exercises the
generic pattern. Parsed composition patterns and resolved plural templates
are held by the existing bounded object cache, not rebuilt per format.

An exhaustive en-US probe covers all 2,025 pairs × three displays: 5,985 of
6,075 records agree with Node exactly. The 90 differences are all percent
numerators with short/narrow display: Node drops the denominator (`1%` for
percent-per-second), whereas the CLDR composition produces `1%/s`. This
is reported separately from CLDR-version differences; the engine retains
the requested denominator. Regressions exercise every pair/length without
throwing, checksum the 5,985 agreement cases, and retain detailed Node
outputs/parts for dedicated and generic paths across seven locales.

Number ranges now use CLDR's numeric range pattern and approximately symbol,
with separate bounded caches (16 locale/numbering-system entries) for numeric
symbols and parsed range metadata. Unit and currency-name ranges select a
shared plural category, then share equivalent unit/name affixes. Currency,
percent and sign modifiers share only when equivalent and sufficiently
explicit; scientific exponent fields retain their endpoints. Range emission
moves endpoint strings into one output vector and reserves the encoded
output once. Source fields remain startRange/endRange/shared; adjacent
literals coalesce at the range boundary.

The supplemental range record also carries the complete CLDR plural-range
category matrix, defaulting unspecified pairs to other. ICU4X's public
PluralRulesWithRanges resolver explicitly restricts correctness to positive
ascending ranges; its compact fallback is unsuitable for cases such as
−1 to 1 (English needs plural rather than singular) or Arabic two→one.
The locale's real cardinal rules still select each endpoint's category.
Packed unit/currency categories are selected directly through ICU4X's
public decode API, without searching for artificial numeric operands.
That API is gated by icu_plurals/datagen: the guest enables this feature,
adding four pure Rust helper packages and its std/export support. LTO
prunes unused export/OS code; the guest imports remain memory and the
existing offscript:intl host functions. The panic profile is abort. No
new host Cargo feature is needed, including default-features=false.

Numeric metadata now supplies localized NaN and exponent symbols for the
locale/numbering-system pairs present in the JSON release. Percent uses
the matching numeric pattern/sign data, fixing Arabic native-percent
spacing and controls. Special decimal signs retain their bidi literal
parts. Currency alpha-next-to-number spacing is disabled for NaN/infinity,
so an ISO prefix is not incorrectly spaced as if infinity were a digit.
The JSON archive omits root symbol sets for some non-default systems
(for example en+arab); it does not supply authoritative replacement
symbols for those pairs. Existing numbering-system fallback remains there;
no symbols are borrowed heuristically from an unrelated locale.

Observed range differences from Node 24.16.0 are reported separately from
CLDR-version changes:

- Polish USD/CAD symbol outputs retain the carried ICU4X forms (US$/CA$),
  versus Node's USD/CAD; narrow-symbol/name tests select agreement cases.
- Node's ISO-prefix parts can label identical fractions shared and the
  separator endRange (USD NBSP 1.00–2.00). This implementation keeps numeric
  fields with their endpoint and the separator shared. ISO strings are
  regressed separately from those Node source-span anomalies.
- With ar-EG meter, scalar −1 and 1 both format as `متر`. ECMA-402's
  formatted-string equality rule gives the shared numberless form; Node
  instead emits `؜-١ – ١ متر` for that range.
- Arabic scientific negative ranges keep both sign affixes here:
  `؜-٢أس٠ – ؜-١أس٠`, versus Node's `؜-٢أس٠ – ١أس٠`. Sharing only that
  sign could collide with the distinct −2→+1 range. This conservative
  collapse policy preserves the specification's ambiguity constraint.

Narrow currency symbols missing from the narrow map now fall back to the
standard localized symbol before the ISO code (for example ar-EG KWD).
Bidi controls inside those symbols are literal parts. Added numeric-symbol
regressions cover default systems and the explicit ar-EG arab/latn pair.

Additional Node differences found by the magnitude-range probe:

- For adjacent BigInts 12345678901234567890n and 12345678901234567891n,
  Node emits `~12,345,678,901,234,567,890 bytes`; the engine emits
  `12,345,678,901,234,567,890–12,345,678,901,234,567,891 bytes`. The regression uses more separated
  BigInts where Node agrees.
- Compact percent has existing scalar differences: fr `k %` here versus
  Node `k %`, and de NBSP before `%` here versus Node space. Node also labels
  the percent field `unit` in those compact ranges, rather than percentSign.
  en-US/ja collapse policy keeps the compact magnitude on both endpoints
  in Node; this implementation can share an identical compact+percent suffix.
  The resulting strings remain unambiguous and use the carried CLDR patterns.

The cost model separates fixed carried bytes from decoded state. The new
blob bytes are immutable host file-backed data; selecting a locale does
not decode a unit catalogue. A unit object retains only its first-used
record/patterns and resolved templates. A repeated format uses that object
entry and template; it does not rebuild a formatter, parse the CLDR pattern,
or copy a locale table. Cache eviction releases entries, while shared
provider payloads survive only through bounded caches or live formatter
references. Numeric range metadata and symbols have independent bounded
caches and never request unit markers. A decimal-only program loads no
unit record. Percent's small numeric-pattern record is independent of
unit-name data.

Ranges currently render scalar endpoints to apply the specification's
formatted-string equality test; plural-sensitive ranges then select the
CLDR range category and render the endpoints with that shared category.
This repeats numeric rounding/parts work for named ranges, but reuses the
cached formatters and templates. It is a remaining range-specific cost;
scalar decimal, percent and currency paths do not do this work. Range output
moves its endpoint strings rather than cloning the assembled part vectors.

Range policy follows [PartitionNumberRangePattern](https://tc39.es/ecma402/#sec-partitionnumberrangepattern),
[FormatApproximately](https://tc39.es/ecma402/#sec-formatapproximately) and
[CollapseNumberRange](https://tc39.es/ecma402/#sec-collapsenumberrange).
The approximation sign/index may depend on locale, numbering system and
format options; accounting negatives and numberless unit forms follow
ICU's omission policy. Collapsing must keep distinct ranges distinguishable.

The Node oracle is v24.16.0 with ICU 78.3 / CLDR 48.0 / Unicode 17.0.
The source decision preserves the engine's CLDR 48.2.1 throughout; it does
not upgrade DateTimeFormat, PluralRules, RelativeTimeFormat, ListFormat or
Collator, or start work on the deferred constructors. For example Polish
USD retains `1,00 US$` here versus Node's `1,00 USD`.

The complete guest module grows from 391,819 to 469,669 bytes: its code
section grows from 379,090 to 437,408, its data section from 11,349 to
30,606. These are fixed engine code/constants, including the newly enabled
ICU export feature; they are separate from the 139,139-byte default locale
blob increment. The host-binary comparison below includes both costs.

### Supplement-round measured costs

The comparison is against the previous styles implementation at `ab91dcbe`
(the task-start main `6a993e8a` merged into `025d06de`), built before these
changes, with matching Cargo features. Runtime source measured here is
`8e49eac6`. Files named `units-*.json` under `bench/intl/number-styles/`
retain the raw results; the older files above describe the first landing.

| Artifact, bytes | Previous default | New default | Added default | Previous all locales | New all locales | Added all locales |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Locale blob | 6,128,352 | 6,267,491 | 139,139 | 15,396,842 | 15,837,731 | 440,889 |
| Host CLI | 130,187,624 | 130,404,560 | 216,936 | 139,471,896 | 139,990,640 | 518,744 |

The checked-in all-locale supplement alone is 440,913 bytes; importing it
into the existing blob removes its separate header overhead. The default
locale-data increment is 135.88 KiB, below the 150 KiB threshold. The
77,850-byte fixed guest-module increment is reported separately above.
No new host Cargo feature is required. `intl-all-locales` includes the
supplement's other locales, as it does the existing data. The embedder's
`default-features = false` configuration includes the default data unchanged;
its exact unit, compound and range fixture smokes pass.

Instructions are user-space `perf stat -e instructions:u` counts, pinned
to CPU 2. Each process starts with cold formatter/data caches and warm
compiled-module caches. Three runs per loop count retain their raw samples.
First-call estimates subtract the zero-call median from the one-call median;
thousandth-call estimates subtract 999 from 1,000. Those differences include
startup variation, so the final column amortizes 10,000 minus 1,000 calls
and is the stronger check on recurring cost.

| Style / operation | Default first | Default thousandth | All first | All thousandth | Steady default / all |
| --- | ---: | ---: | ---: | ---: | ---: |
| decimal | 73,437 | 30,809 | 80,452 | 30,953 | 30,910.9 / 30,911.5 |
| percent | 92,668 | 26,039 | 96,160 | 28,662 | 31,606.9 / 31,605.7 |
| USD currency | 154,090 | 54,349 | 161,295 | 46,424 | 48,421.4 / 48,422.1 |
| kilometer unit | 148,510 | 49,408 | 154,158 | 48,484 | 49,638.7 / 49,638.5 |
| byte unit | 145,505 | 49,294 | 143,063 | 49,284 | 49,281.6 / 49,281.2 |
| byte-per-second unit | 184,869 | 46,635 | 182,935 | 54,345 | 50,367.4 / 50,367.6 |
| byte-per-second range | 276,154 | 118,678 | 282,420 | 125,973 | 125,043.8 / 125,042.9 |

| Existing scalar path | Default steady before → after | Change | All steady before → after | Change |
| --- | ---: | ---: | ---: | ---: |
| decimal | 31,043.8 → 30,910.9 | -0.428% | 31,043.0 → 30,911.5 | -0.424% |
| percent | 31,772.1 → 31,606.9 | -0.520% | 31,773.0 → 31,605.7 | -0.526% |
| USD currency | 48,453.1 → 48,421.4 | -0.065% | 48,454.1 → 48,422.1 | -0.066% |
| kilometer unit | 49,646.2 → 49,638.7 | -0.015% | 49,646.3 → 49,638.5 | -0.016% |

The first currency estimate is 156,507 → 154,090 instructions for the
default set. Whole-process subtraction is sensitive to startup variation;
the raw samples retain that uncertainty. The amortized repeated-call
measurements above are used to assess scalar-path regressions.

Memory below is **RssAnon**, in KiB, measured after the operation's temporary
values are released while formatter objects remain live. Five fresh
processes per sequence are retained in the raw files. Absolute medians and
medians of within-process stage differences are separate statistics.

| Stage in the new staged run | Default RssAnon | Default added at stage | All RssAnon | All added at stage |
| --- | ---: | ---: | ---: | ---: |
| start | 4,860 | 0 | 4,848 | 0 |
| decimal | 4,972 | 112 | 4,964 | 112 |
| currency | 4,992 | 20 | 4,984 | 20 |
| byte | 5,000 | 8 | 4,992 | 8 |
| compound | 5,008 | 8 | 5,000 | 8 |
| range | 5,016 | 8 | 5,008 | 8 |

| Isolated first use | Default RssAnon / increase | All RssAnon / increase |
| --- | ---: | ---: |
| currency | 4,976 / 108 KiB | 4,968 / 104 KiB |
| byte | 4,976 / 104 KiB | 4,972 / 104 KiB |

The staged currency and unit increments are reported separately from the
fixed engine cost. Initial decimal use retains more anonymous memory than
the prior implementation, consistent with the roughly 19 KiB larger guest
constant section. Small 4 KiB absolute variations remain visible across
fresh processes. Whole-process RSS is deliberately not used for these claims.

The final locale audit exercised all 6,075 compound/length combinations at
all 46 configured default tags: **279,450 formatters**, formatting 1, 2 and
their range, without errors. The all-locale binary exercised every simple
unit/length at all 766 CLDR unit-data tags: **103,410 formatters**, also
without errors. The Slovenian all-locale smoke agrees with Node exactly,
including −1→1's shared few form (`bajti`, rather than endpoint `bajt`).

The uppercase numbering-system option row is a specification-version
difference, rather than unavailable data: current ECMA-402
[CanonicalizeUValue](https://tc39.es/ecma402/#sec-canonicalizeuvalue)
regularizes option case, so ar-EG with LATN resolves latn here. Node 24
retains its older default-arab behavior. The engine keeps the current
algorithm; it does not add an option-case exception to match that oracle.

### Supplement-round sweep and checks

The exact same 462-row NumberFormat option sweep has **74 differing rows
before, 16 after** (388 → 446 exact agreements). The 336-row style/notation
sweep improves 40 → 12 differences. Bounds/coercion remains 0/146
differences. Other constructors remain 281/375 differences: their data and
implementations were not changed. The deferred constructors are still deferred.
`units-sweep-results.json` records both runs; `units-*-differences.json`
retains each remaining row's options, strings, parts and resolved options.

| Remaining NumberFormat sweep differences | Rows | Cause / example |
| --- | ---: | --- |
| Non-default numbering-system symbols | 8 | JSON omits root aliases/symbol sets: en+arab uses `-١٢,٣٤٥.٦٧٩` here versus Node `؜-١٢٬٣٤٥٫٦٧٩`; ar+thai/hanidec retain Arabic separators versus Node Latin separators. |
| Uppercase numbering-system option | 1 | Current CanonicalizeUValue versus Node 24's older behavior, described above. |
| Compact percent | 7 | Percent part type differs (`percentSign` here / `unit` in Node); fr/de spacing and ar trailing bidi controls also differ. Default noncompact percent now agrees. |

The style/notation sweep's remaining rows are eight Polish USD-symbol
records (US$ versus USD) and four Arabic compact-meter records. For the
latter, Node's `؜-١٫٢ ألف مترًا` differs from this engine's
`؜-١٫٢ ألف متر`; this compact-unit inflection remains a follow-up rather
than a locale-specific patch. It is not a missing-unit error.

No sanctioned simple unit or sanctioned per-compound now throws for missing
data in the carried locale set. Invalid identifiers/options and NaN range
endpoints still throw their required validation errors. Numbering-system
fallback differences above are explicitly unresolved; the JSON source lacks
the root fields needed to replace them authoritatively.

Checks on the unchanged runtime source `8e49eac6`:

| Check | Result |
| --- | --- |
| JS regressions, default + unoptimized | 1,762 passed, 0 failed |
| Library | 604 passed, 31 ignored, 0 failed |
| CLI | 27 passed, 0 failed |
| Interpreter corpus, threshold 2 + encode check | passed (667.6 s) |
| Interpreter corpus, threshold infinity + encode check | passed (136.9 s) |
| agents.py check | passed |
| default-features=false | build and three exact Node fixture smokes passed |
| intl-all-locales | build, exhaustive simple-unit coverage and exact Slovenian smoke passed |
| Offline regeneration | byte-identical checked-in supplement |
| Performance gate | all 54 checks passed; Zoo output byte-identical |

Every check ran sequentially in the requested foreground scope with a timeout;
no Test262 suite was run and no scope/process group was signalled. The gate
uses the task-start `origin/main` baseline `6a993e8a`, built before changes,
with score/identical-score budgets 5%, compile 15%, and output 2%. Raw gate
and command-status evidence is in `units-perf-gate-results.json` and
`units-validation.json`. The final audit replay of all 16 NumberFormat
regression variants also passes. The current option-case canonicalization
is retained deliberately, as described above. Runtime source matches the final checks and measurements.

To reproduce the extra fallback coverage, run `coverage.py --default OFFSCRIPT
--all OFFSCRIPT_ALL --archive VERIFIED_CLDR_ZIP --out RESULTS.json` under the
same foreground scope. It obtains identifiers and the archive pin from the
generator; it imports no external test suite. It checks 279,450 default
compound/length/locale combinations and 103,410 all-locale simple-unit
combinations, formatting both endpoints and their range.

### Final main integration block

The required final fetch succeeded at `origin/main` **f3e4ee38** (the
previous styles landing is its squashed parent **a9fee470**). The actual
`git merge origin/main` did not merge cleanly: conflicts were reported in
`bench/intl/number-styles/{measure,memory}.py`, `crates/intl-host/build.rs`,
`crates/intl/{number,number_styles}.rs`, `docs/intl-number-styles.md`,
`docs/intl.md`, and binary `src/intl.wasm`.

Following the explicit instruction not to force a conflicting merge, the
merge was aborted. HEAD and every tracked source file were restored to the
validated branch state; no conflict was resolved by choosing a side, and
no branch was pushed. The feature remains on `agent/intl-units` and needs
integrator resolution against that squashed main history before landing.
The clean task-start main merge `ab91dcbe` is present; the later conflicting
main merge is not. `units-validation.json` retains both commit IDs and the
conflict list. All reported checks apply to the feature branch's runtime
source `8e49eac6`, not to a fabricated merged head.


---

Raw evidence files over 30 KiB that this note links to are not on `main`. They are on branch `agent/intl-units` at commit `756a8bd8`.
