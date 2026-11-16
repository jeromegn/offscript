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
| `test --test js_regressions`, `FERROSCRIPT_JS_VARIANTS=default,unoptimized` | 1,752 passed, zero failed | 2,400 s |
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
