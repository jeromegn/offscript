# URL platform built-ins

Standalone branch measurements below are historical. The merged option layout, interaction checks, conformance reruns and combined costs are in [web-platform.md](web-platform.md).

Work starts from `88555121` on `agent/web-url`. The authoritative algorithms
are the [URL Standard](https://url.spec.whatwg.org/) and
[URL Pattern Standard](https://urlpattern.spec.whatwg.org/).

## Implementation and inclusion

URL and URLSearchParams are implemented in the shared Wasm GC runtime. Their
parsing, percent encoding, form decoding, IP address handling and mutation stay
in Wasm. There is no JavaScript implementation to parse at application startup
and no embedder hook. Constructors, methods and accessors use the runtime's
native function metadata and native Function.prototype.toString path.

`JavascriptOptions.web_url` defaults to true in Script and Browser. Test262
forces it off, as do closed native TypeScript programs. The option is included
in the central option bits used by runtime, unit, lazy and precompiled runtime
identities. Rebuild precompiled runtimes when upgrading.

The globals begin as configurable lazy accessors. First reading a global
materializes that interface and installs a writable, configurable,
non-enumerable data property. Assigning or defining a replacement first does
not materialize the intrinsic. URLSearchParams can materialize privately
through a URL even when its public global has been replaced or deleted.

URL instances retain a serialized string, an existing I32Array of component
boundaries and flags. href returns that string. Components use the engine's
bounded string-slice policy, which copies a small slice of a large backing
array instead of retaining the large array. Parser work arrays are temporary.
The parameter object and decoded ordered list materialize on first access;
mutations synchronize in both directions and preserve searchParams identity.
Brands are private identity markers in the existing object value slot. They
follow objects across realms. No instance registry retains completed URLs.

URLSearchParams uses a private dense array of alternating names and values.
It never calls replaceable Array methods for internal storage or iteration.
Sorting is stable O(n log n), with scratch proportional to the list size.
Iterators read the live list, including replacements after URL.search changes,
and release their owner on exhaustion. Removed slots are cleared.

No new struct or array Wasm types are introduced. The URL group adds 18
canonical function signature types. Measured presence is recorded below.

## Domain processing

The existing normalizer uses ICU4X Unicode 17 compiled data in a separate
linear-memory Wasm module (`crates/normalizer`, `src/normalizer.wasm`). Intl
is independently linked and does not expose a UTS #46 service. The normalizer
contains NFC/NFD/NFKC/NFKD operations, not IDNA mapping or validity tables.
This group does not repurpose String.prototype.normalize or depend on
replaceable JavaScript globals. Its existing linear-memory UTF-16 buffers
shrink after a sufficiently smaller operation (below a quarter of a capacity
larger than 64 Ki units); the Wasm memory itself retains its high-water size.
See [normalizer storage](string-normalize.md#the-normalizer). IDNA mapping and
label scratch belong to the current operation and become collectible afterward.

Domain processing implements nontransitional UTS #46 with CheckHyphens,
UseSTD3ASCIIRules and VerifyDnsLength false, and CheckBidi/CheckJoiners true.
The runtime uses the existing NFC normalizer and new, compact generated
Unicode 17 mapping, mark, combining-class, joining-type and bidi metadata.
The checked-in binary is **134,040 bytes**: 9,339 ranges and 21,968 mapping
bytes. `scripts/generate_url_idna.py` generates it from official Unicode data;
source data remains under target/. No third-party implementation is included.

Punycode encoding/decoding follows RFC 3492. The private domain-to-Unicode
rendering operation returns the original ASCII domain on validation failure;
public URL getters keep the serialized ASCII domain. Unicode input is mapped and
normalized before label validation, with ContextJ and domain-wide bidi checks.
Under the current URL standard, ASCII input is accepted after lowercasing and
forbidden-character checks even when an A-label is not valid UTS #46. Thus
`https://xn--/` is accepted; Node 24 rejects it. This is a documented standards
change, not an omitted Punycode check. Mixed Unicode/A-label input validates
its decoded labels.

The data version matches the engine's Unicode 17 NFC engine. The current WPT
IDNA table includes seven domains containing Unicode 18 CJK characters; those
remain unsupported. Updating only the validity table would be incomplete:
Unicode 18 also adds combining classes the Unicode 17 normalizer does not know.
Object URL store operations (createObjectURL/revokeObjectURL) are intentionally
out of scope.

## Validation and measurement

Upstream WPT JSON data is downloaded only under `target/web-url/wpt`.
`benchmarks/web-url/conformance.py` is an original driver for those tables;
it does not use an upstream implementation or browser harness. Regression
stdout is produced with Node 24.16.0 at the specified Nix store path.
No Test262 tests are run.

Node 24.16.0's lazy URL.searchParams implementation calls a replaceable
Array.prototype.push: replacing it makes the first getter throw. This runtime
uses private native operations as required by the specification. The regression
checks that case only on Ferroscript and prints the standard result on Node.

The Web IDL sequence conversion completes nested string conversions before
the constructor rejects a tuple with the wrong length. Node 24 checks tuple
lengths before these conversions; the regression normalizes that Node difference.

The JSON selection currently passes 904/904 urltestdata, 284/284 setters,
87/87 toascii, 7/7 UTF-8 percent-encoding, and 2,668/2,675 IdnaTestV2 cases.
The empty IDNA input is skipped exactly as the upstream URL-based driver does.
The seven IDNA failures are the Unicode 18 cases described above.
The browser-free synchronous selection passes 481 tests; 71 tests requiring
FormData, Request or Response are skipped, and browser IDL harness tests are
not run. The regression passes native, threshold-2 tiered and interpreter-only.

A large invalid-URL WPT driver exposed a pre-existing source registry underflow:
lazy stack-trace line tables increased a script's release weight without charging
the registry. Line-table publication and its byte charge now use the registry's
existing eviction lock; repeated lookups remain lock-free. This accounts for
live host memory rather than masking the underflow with saturating arithmetic.

## URL group presence and operation cost

The baseline binary was rebuilt from the exact `88555121` source files with
`scripts/agent-cargo.sh`. Both binaries use the same test262 Cargo profile.
Warm-page measurements use the supplied page, tiered mode at its default
threshold, CPU 16, seven alternating samples and a 0.2 ms /proc RssAnon sampler.
Peak RssAnon is a sampled lower bound, not an exact high-water value. All major
fault counts are zero. Instruction counts are the primary metric on this shared
host; fault/RSS differences of this size are noise, not memory savings.

| Completed group | Runtime Wasm bytes | Native text bytes | Page instructions | Page faults | Peak RssAnon KiB | Empty-script live heap bytes | Canonical types |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Baseline `88555121` | 1,760,297 | 8,507,392 | 153,959,394 | 5,164 | 18,336 | 368,600 | 1,013 |
| + URL / URLSearchParams | 1,925,778 | 8,638,464 | 154,071,382 (+0.0727%) | 5,142 | 18,312 | 370,840 | 1,031 |

Inclusion adds 165,481 Wasm bytes, 128 KiB native text, 2,240 live guest heap
bytes, and 18 canonical function signature types; it adds no struct or array
types. The Unicode table is charged once, with an explicit immutable
configuration marker. Constructors/prototypes/brands remain unmaterialized
following an empty script. Pre-GC heap allocation is 489,232 versus 486,992
bytes with the option off. Raw samples are in [presence-url.json](web-url/presence-url.json).

The following counts are medians of three warmed N-minus-zero process counts,
including the JavaScript loop, calls, result property access, allocation and GC.
They are **not isolated parser-kernel counts**. Construction reads href.length;
get reads the returned value's length. Inputs and iteration counts are in
`benchmarks/web-url/operations.py`. The long query contains 12,288 ASCII bytes.
Node is the requested 24.16.0 binary. No latency claim is made: host load ranged
from 20.7 to 21.4 during this batch.

| Operation | Ferroscript instructions/op | Node instructions/op |
| --- | ---: | ---: |
| Absolute URL | 4,189.39 | 4,061.68 |
| Relative URL with a string base | 7,128.06 | 7,132.07 |
| URL with a long query | 181,175.47 | 205,335.50 |
| searchParams.get, fifth key | 1,104.02 | 285.32 |

Construction does not meet the requested hundreds-of-instructions goal; get
also retains a substantial generic call/brand/conversion cost. There are no
per-character host calls. Canonical short URLs scan one-byte Wasm GC storage
and allocate offsets/state plus the public wrapper. href reuses the serialized
input when it is already canonical. Relative resolution copies one combined
serialization, then validates it with the same kernel. General parsing and
setters still materialize temporary component slices and serialize once on
commit. Those slow paths remain larger than the canonical kernel.

An eight-byte SWAR query guard reduces this long-query workload from
433,057.95 to 181,175.47 instructions/op (58.2%). Flagged blocks use the original
scalar boundary/encoding checks. A specialized native get entrypoint and direct
private-cell/string comparison reduce get from 1,921.01 to 1,104.02 (42.5%).
Both changes preserve the correct general paths. The path normalizer uses one
byte buffer and cursor rewinds for dot segments, avoiding repeated flattening
or accumulated-path copies. IDNA maps into an exact-size UTF-16 buffer instead
of retaining a 36-times-input scratch bound. Decoded small strings and deleted
large parameter capacities are trimmed so they cannot retain huge backing
arrays. Raw operation samples are in [operations-url.json](web-url/operations-url.json).


## URLPattern

URLPattern is also implemented directly in the shared Wasm runtime. Its
constructor overloads, Web IDL dictionary conversion, lenient constructor-string
parser, strict component tokenizer/parser, canonicalization, getters, test and
exec use native functions. The parser emits private component records and
compiles regular expressions through the engine's existing RegExp compiler.
No JavaScript prelude or embedder hook is needed: the existing native parser
and RegExp operations keep the data path in Wasm and avoid replaceable globals.

`JavascriptOptions.web_url_pattern` defaults to true in Script and Browser,
and is forced off for Test262 and closed native TypeScript programs. It has its
own cache-identity bit. Turning this option off removes the Pattern group.
Turning web_url off hides URL/URLSearchParams; while Pattern remains enabled,
the private URL parser and domain data remain as a dependency. Turn both off
to remove that dependency completely. The configurable lazy global has the
same replacement behavior as URL. No new struct/array types are introduced.
The final pass broadens private reference parameters to reuse existing native
function signatures in 27 helpers. This reduces the cumulative signature count
from 21 to **6**; Pattern itself adds none beyond the private URL dependency.
Typed reference checks add about 1% to URL construction in the measured loops,
in exchange for avoiding 15 canonical type registrations at every process
startup/exit. The historical URL row above is the first-group measurement.

Each instance owns eight compact component records, canonical pattern strings,
and the compiled RegExp records actually needed. Exact case-sensitive literals
and full wildcards match directly. test avoids result objects, group arrays and
wildcard component slices; exec constructs the required inputs/component/group
records in specification order. Patterns never invoke RegExp.prototype.exec or
other replaceable prototype methods. Internal arrays and returned array data
properties bypass inherited indexed setters. Identifier validation uses two
lazily created Unicode-property RegExp records shared per realm; this cache is
bounded at two entries. Duplicate-name validation scans at most 16 prior parts
before materializing a temporary native map, which dies after compilation.
Instance-owned regex records follow the existing RegExp cache: at most 1,024
compiled programs and 2 MiB, LRU by (source, flags), with handle validation and
recompilation after eviction. The shared engine can retain its four most recent
subject strings until replacement; its linear-memory buffers shrink retained
capacity after smaller inputs but Wasm linear memory keeps its high-water size.
These existing costs also apply to Pattern matching; see
[RegExp lifetime and bounds](regexp-engine.md#lifetime-and-bounds).
There is no global pattern/instance registry.

The native RegExp records enable both Unicode grammar and Unicode-set parsing
(the existing backend represents these with separate bits). This rejects
identity escapes such as \m and \H, while allowing valid nested named groups.
URL/URLSearchParams/URLPattern are rejected by structuredClone with
DataCloneError; they are not serializable platform objects.

All **369/369** urlpatterntestdata JSON cases pass, plus **3/3** synchronous
constructor/hasRegExpGroups WPT tests. Browser HTML/IDL tests and tentative
compare/generate extensions are outside this selection. The class regression
passes native, threshold-2 tiered and interpreter-only, including Unicode
domains, all overloads, component modifiers, named/numbered/optional groups,
subclasses, result ordering, duplicate-name validation beyond 16 parts, and
replacement of relevant global/prototype intrinsics.

Node 24 differs in several observable corners. Its test uses a replaceable
RegExp.prototype.exec; its result group key order can differ from part order;
its URLPattern tag is Object; and its dictionary conversion order and numeric
member conversion differ from Web IDL. Current-standard special-query
canonicalization percent-encodes apostrophes, whereas Node leaves them literal.
The regression normalizes Node's display differences and separately asserts the
specified behavior on Ferroscript. These are not used to excuse WPT failures.

A simple `/products/:id` pattern tested against a fixed absolute URL costs
**6,883.79 instructions/call**, versus **5,601.95** on Node (1.229x). This is the
same warmed N-minus-zero method as above, three medians, 200,000 calls, including
URL parsing and the JavaScript loop. These are instruction
counts rather than latency claims. The final batch had load 5.9–6.2.
Remaining repeated work is argument/brand
conversion, URL parsing, pathname extraction and the existing RegExp call.
Constructor token/part allocations and emitted regex-source strings are
temporary; constructor string building can still flatten ropes for large
patterns. Arbitrary regex execution inherits the engine's RegExp behavior. Raw
samples, including a repeat of the URL workloads after the private-array fix,
are in [operations-pattern.json](web-url/operations-pattern.json).

## Final cumulative presence

The final seven alternating samples use a fresh runtime cache after signature
consolidation. Baselines are remeasured per batch because instruction counts
still vary slightly with process layout and runtime loading on this host.
The last percentage uses its paired baseline, rather than a historical sample.

| Completed group / paired baseline | Runtime Wasm bytes | Native text bytes | Page instructions | Page faults | Peak RssAnon KiB | Empty-script live heap bytes | Canonical types |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Baseline, URL batch | 1,760,297 | 8,507,392 | 153,959,394 | 5,164 | 18,336 | 368,600 | 1,013 |
| + URL / URLSearchParams | 1,925,778 | 8,638,464 | 154,071,382 (+0.0727%) | 5,142 | 18,312 | 370,840 | 1,031 |
| Baseline, final batch | 1,760,297 | 8,507,392 | 153,929,417 | 5,177 | 18,340 | 368,600 | 1,013 |
| + URLPattern and signature consolidation | 1,940,947 | 8,716,288 | 154,048,374 (+0.0773%) | 5,157 | 18,276 | 369,000 | 1,019 |

Final inclusion adds 180,650 Wasm bytes, 208,896 native text bytes, 400 live
guest heap bytes and six canonical function types. Pre-GC allocation is
487,392 bytes, versus 486,992 for the baseline. No constructors, prototypes,
instance brands or Unicode identifier regexes materialize after an empty
script. The IDNA binary is fixed linear-memory/runtime data, included in Wasm
size rather than live guest heap; native text is compilation cost, distinct
from live objects and temporary constructor/parser allocations. Sampled RSS
is again a lower bound, and the small difference is not evidence of savings.
The final +0.0773% instruction result is below the task's 0.2% budget.
Raw samples are in [presence-pattern.json](web-url/presence-pattern.json).

The final URL operation rerun measures 4,236.43 instructions for an absolute
URL, 7,205.24 for a relative URL, and 181,222.10 for the long-query URL, versus
Node's 4,090.63, 7,167.89 and 205,146.51. The extra reference checks from
signature sharing account for a small construction tradeoff; the requested
hundreds-of-instructions construction target remains unmet. searchParams.get
still costs 1,104.01 instructions. Node get is noisier because the process
measurement includes JIT/tiering activity: the seven-sample repeat has median
302.50, range 274.02–313.46, versus 1,104.01 (range 1,104.01–1,104.02) here.
Those repeat samples are included with the raw operation data.

## Embedder use

The default Script options expose all three interfaces on first read. No JAWSM
hook or embedder implementation is required. Keep normalizer and regexp_engine
at Auto (the default) or Always: URL names now trigger normalizer inclusion and
URLPattern triggers both services. Their existing Never setting explicitly
removes the corresponding engine and retains its documented internal-error
behavior if a dependent operation reaches it; it cannot supply Unicode IDNA or
Pattern regex execution. Neither public API calls replaceable String.normalize
or RegExp functions.

Assign to, delete or define the configurable global property to supply an
embedder implementation. Set web_url=false and web_url_pattern=false before
building to remove both groups and their private parser dependency. The flags
are independent when only the public constructors should be disabled. Cache
and precompiled-runtime identities contain both flags; rebuild precompiled
runtimes after upgrading. No object URL store or hooks are installed.

## Final checks

After committing both class groups, `git fetch origin && git merge origin/main`
reported Already up to date. The final checks ran sequentially, each in the
foreground under `systemd-run --user --scope -q -p MemoryMax=24G
-p MemorySwapMax=0 -- timeout N ...`; logs remain under target/web-url/final.

| Check | Result |
| --- | --- |
| scripts/agent-cargo.sh test --test js_regressions, FERROSCRIPT_JS_VARIANTS=default,unoptimized, timeout 3600 | 1,550 passed; 0 failed, 775 scripts |
| scripts/agent-cargo.sh test --lib, timeout 3600 | 520 passed; 24 ignored; 0 failed |
| scripts/agent-cargo.sh test --test cli, timeout 1800 | 21 passed; 0 failed |
| python3 scripts/agents.py check --path ., timeout 120 | passed |

Both class regressions also pass native run, tiered with threshold 2, and
interpreter-only with threshold inf. Their checked-in stdout files were
generated by `/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node`.
No Test262 runner, adapter, ledgers, gates or agent scripts were changed, and no
Test262 selection was run. No other branch was merged and nothing was pushed.
