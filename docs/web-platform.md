# Integrated web platform

Standalone output now defaults to the [names policy](#names-policy-for-closed-standalone-programs). Earlier conservative-policy reports below are historical.

Integrated from main `88555121`, URL `2a68ca86`, Streams `c4ac100d`, and global
facilities `88ebeca7`, in that order. The implementations run inside the shared
Wasm GC runtime; no embedder JavaScript or runtime source evaluation is needed.
The CLI uses Script defaults. Browser normally supplies its own global event
loop/window facilities, while retaining pure computation APIs.

In the table, S/B/T mean Script/Browser/Test262 public defaults. Boolean fields
default to true. Tri-state fields default to None (Script on, Browser off);
Some(true/false) overrides Script/Browser. Test262 always omits the optional
web groups, even with an explicit true. Its pre-existing intrinsic-only timer
lowering is retained; this is not a public web-timer installation. No Test262
suite was run for this integration.

| API (including pre-existing APIs) | JavascriptOptions field | S / B / T | Embedder hooks | Known gaps / notes |
| --- | --- | --- | --- | --- |
| TextEncoder, TextDecoder | text_codecs | on / on / off | JAWSM.textDecoderFallback | Native UTF-8 and UTF-16LE; legacy codecs need the factory. [Codec notes](text-codec.md). |
| DOMException | web_exceptions | on / on / off | None | Stack representation follows engine Error behavior. [Built-ins](web-builtins.md). |
| atob, btoa | web_base64 | on / on / off | None | Binary strings, not arbitrary Unicode strings. [Built-ins](web-builtins.md). |
| EventTarget, Event, CustomEvent | web_events (tri-state) | on / off / off | JAWSM.webEventHooks({now, reportException}) | Flat targets; no DOM tree, shadow tree or browser default actions. [Built-ins](web-builtins.md). |
| AbortController, AbortSignal (abort, timeout, any) | web_abort (tri-state) | on / off / off | JAWSM.setAbortTimeout | Timer host protocol or hook required; no browser active-time suspension. [Built-ins](web-builtins.md). |
| structuredClone | web_clone | on / on / off | Existing buffer storage hooks | Same-agent clone/transfer. URLs and nonserializable platform objects reject. Streams always reject transfer. [Built-ins](web-builtins.md). |
| URL, URLSearchParams | web_url | on / on / off | Existing normalizer service | Unicode 17 IDNA; seven Unicode 18 cases unsupported. Object URLs require Blob/File. [URL](web-url.md). |
| URLPattern | web_url_pattern | on / on / off | Existing normalizer/regexp services | Parser retained privately when URL is disabled. No experimental generate/compare. [URL](web-url.md). |
| ReadableStream, ReadableStreamDefaultReader, ReadableStreamBYOBReader, ReadableStreamDefaultController, ReadableByteStreamController, ReadableStreamBYOBRequest | web_streams | on / on / off | JAWSM.streams byte-body bridge | Default/BYOB/from/tee/iteration/piping; no cross-realm stream transfer, owning streams or WebAssembly.Memory. [Streams](web-streams.md). |
| WritableStream, WritableStreamDefaultWriter, WritableStreamDefaultController | web_streams | on / on / off | JAWSM.streams | Private AbortSignal remains when public abort is disabled. No stream transfer. [Streams](web-streams.md). |
| TransformStream, TransformStreamDefaultController | web_streams | on / on / off | JAWSM.streams | No stream transfer. Three older external expectations differ from current cancellation algorithms. [Streams](web-streams.md). |
| ByteLengthQueuingStrategy, CountQueuingStrategy | web_streams | on / on / off | None | One intrinsic size function per strategy per realm. [Streams](web-streams.md). |
| TextEncoderStream, TextDecoderStream | web_streams AND text_codecs | on / on / off | Codec fallback; byte bridge | Same native codec limits; both options required. [Streams](web-streams.md). |
| CompressionStream, DecompressionStream | web_compression (tri-state), Cargo web-compression | on / off / off | Engine-provided pure-Rust host ABI | deflate, deflate-raw, gzip, RFC7932 brotli; requires Streams. [Compression](web-compress.md). |
| self, global addEventListener/removeEventListener/dispatchEvent, onerror/onunhandledrejection/onrejectionhandled | web_global_events (tri-state) | on / off / off | Existing event hooks | Worker-like flat target; self is a replaceable own property, no WorkerGlobalScope interface. [Globals](web-global.md). |
| ErrorEvent, PromiseRejectionEvent, reportError | web_global_events (tri-state) | on / off / off | Existing exception reporter | Source positions currently empty/zero. No-listener exit/diagnostics retain prior policy. [Globals](web-global.md). |
| setTimeout, clearTimeout, setInterval, clearInterval | web_timers (tri-state) | on / off / off | Shared host/WASI timers or JAWSM.setAbortTimeout | Callable handlers only; strings throw TypeError. No second scheduler for AbortSignal.timeout. [Globals](web-global.md). |
| Performance, performance (now, timeOrigin, toJSON) | web_performance (tri-state) | on / off / off | Shared-host op 9; JAWSM.setPerformanceClock | Monotonic clock only; no timeline, marks, measures or navigation entries. [Globals](web-global.md). |
| navigator.userAgent | web_navigator (tri-state) | on / off / off | JAWSM.setUserAgent | Single product token; no public Navigator constructor or other navigator mixins. [Globals](web-global.md). |
| MessageChannel, MessagePort, MessageEvent | web_messaging (tri-state) | on / off / off | Same-realm task queue; existing buffer transfer | Same realm only; no Workers, window/global postMessage, BroadcastChannel or external transferable types. Private serializer retained with web_clone=false. [Globals](web-global.md). |
| Headers | web_headers (tri-state) | on / off / off | None | Server guards by default. [Fetch/files/forms](web-fetch.md). |
| Blob, File, URL.createObjectURL/revokeObjectURL | web_blob (tri-state) | on / off / off | None | Requires codecs, Streams and URL; immutable native part lists. [Fetch/files/forms](web-fetch.md). |
| FormData | web_form_data (tri-state) | on / off / off | None | Requires Blob/File; native multipart and URL-encoded codecs. [Fetch/files/forms](web-fetch.md). |
| Request, Response, Body, fetch | web_fetch (tri-state) | on / off / off | JAWSM.setFetchHandler or [private Rust transport](host-fetch.md) | The runtime serves data and blob URLs locally. The transport owns network policy. Browser filtering is opt-in through web_fetch_browser_rules. [Fetch/files/forms](web-fetch.md). |
| Crypto, SubtleCrypto, CryptoKey, crypto | web_crypto + Cargo web-crypto | on / on / off | Engine-owned OS/crypto callback; custom host may omit it | Random/UUID, SHA digests, HMAC, AES, HKDF, PBKDF2, ECDSA, ECDH, Ed25519, X25519 and two-prime RSA (1024–8192 bits). Pure Rust; AES-GCM IVs limited to 1–32 bytes; details are in [Crypto](web-crypto.md). Browser-on is the integrator's assumption. |
| WebAssembly | web_assembly (tri-state) | on / on / off | Engine-owned Rust service; allow_web_assembly policy; realm-aware module loader | Engine-owned JS API, zero-copy shared memories, and host-declared Wasm ES modules. [API and limits](web-assembly.md), [ESM phases and policy](wasm-esm.md), [shared-memory contract](wasm-shared-memory.md). |
| queueMicrotask | Core runtime (no group option) | on / on / on | Existing job checkpoint/reporter | Global error reporting follows web_global_events when enabled. [Host contract](host-contract.md). |
| console: log/info/debug/dir/dirxml/table/warn/error/group/groupCollapsed/groupEnd/trace/assert/count/countReset/time/timeLog/timeEnd | Core runtime (no group option) | on / on / on | Existing stdout/stderr and clock imports | Text output; no interactive inspector. [Host contract](host-contract.md). |

Constructor globals use configurable native lazy accessors. Assignment or
Object.defineProperty can replace them without constructing intrinsic objects.
Streams additionally defer its compiled algorithm closure until a constructor
or method is invoked. Public constructors, methods, accessors and bridge hooks
stringify as native code. Removing a public group does not expose its private
dependencies. In particular public Event/AbortSignal and structuredClone can
be absent while Streams and messaging retain their intrinsic algorithms.

## Merge choices and interactions

The URL merge fast-forwarded. Streams conflicted in backend/lib/repl option
literals and the shared option bit list; both sets were retained. Global
facilities conflicted in the same files and web_builtins::configure. The final
configuration unions private exception/event/abort/clone dependencies, retains
URL/Pattern parser and clone guards, and invokes global configuration once.
Messaging's private serializer now receives the URL clone guard even when the
public structuredClone option is false. Lazy installers and Streams' constructor
registration each run once; constructor names occur once in their public group.

Option bits 19/20/21 select URL/Pattern/Streams. Bits 22–31 encode the five
tri-state global groups (presence and explicit-true bits each). Existing bits
0–18 retain their meanings. All 32 bits are occupied. The old lazy-layout flag
also used bit 31; it now has a separate layout identity suffix, created only
when layout recording is active. Runtime, unit, lazy-program and portable
precompiled keys all use the shared option bitset. Rebuild precompiled runtimes.
The integration unit check exhausts all 1,944 merged-option combinations.

Streams' private export/manifest cleanup is retained for all web groups.
Inclusion diagnostics consistently use its callable-table helper
`testing::has_runtime_function`, replacing URL/global import-manifest searches.
There is one native group installer in web_builtins::group; Streams keeps its
specialized class-shell metadata/dispatcher because it defers the algorithm
closure as well as the global. No duplicate general installer or diagnostic
was added. Existing native metadata/stringification is shared.

The Node-output regression [web-platform-combined.js](../tests/js/web-platform-combined.js)
checks MessageChannel detachment through Encoding streams, timer-triggered and
timeout-triggered pipe cancellation/reason identity/unlocking, URL and stream
clone/transfer rejection through both serializers, DOMException cloning, port
transfer, and stream/timer/message callback error and rejection reporting.
Node 24.16.0 lacks global HTML error/rejection interfaces and treats Encoding
wrappers as ordinary cloneable objects; those required engine assertions run
conditionally with the same checked-in stdout. Node's supported stream transfer
is also conditionally excluded from its oracle run: Offscript must reject it.
Detached decoder inputs correctly count as empty input in both engines.

## Repeated public selections

Public WPT data is pinned to `33926aca0f4313541f0ac5d67d4a4ab949d50b16` and
stored exclusively in target/. The original upstream code is not committed.
`benchmarks/web-platform/fetch-wpt.py` fetches inputs;
`benchmarks/web-platform/conformance.py GROUP` repeats the existing branch
shims with explicit selections. These are browser-free subsets, not full WPT
certification. No third-party source text or suite was added to the repository.

| Selection | Branch report | Combined tree |
| --- | ---: | ---: |
| URL parser | 904 / 904 | 904 / 904 |
| URL setters | 284 / 284 | 284 / 284 |
| ToASCII | 87 / 87 | 87 / 87 |
| Percent encoding | 7 / 7 | 7 / 7 |
| IDNA | 2,668 / 2,675 | 2,668 / 2,675 |
| URLPattern table | 369 / 369 | 369 / 369 |
| Core Streams (62 files) | 1,153 passes, 4 discrepancies | 1,153 passes, same 4 discrepancies |
| Encoding Streams (11 files) | 96 passes, 18 failures | 98 passes, 16 failures |
| Global selection | 66 / 69 | 66 / 69 |

Encoding's two MessageChannel-dependent cases now pass. The remaining 16
failures need unsupported native codecs. Core Streams retains the four
specified/older-expectation discrepancies described in its group notes. Global
retains two self/interface deviations and one incomplete string-timer assertion.
The URL API `.any.js` selection additionally passes 481 assertions (71 skipped);
the Pattern constructor/hasRegExpGroups selection passes 3. Logs and individual
JSON results are in target/web-platform/ and target/web-url/wpt/.

## Combined presence

The exact baseline CLI was built at `88555121` in this worktree, saved under
`target/web-platform/baseline`, then the merged branch was restored and rebuilt.
Both builds use agent-cargo's test262 Cargo profile (this is a build profile,
not a Test262 suite run). Guest heap is measured by the existing
`host::gc_census_probe::measure` against each CLI's own empty unit and runtime
Wasm, then forced GC. The current host links both historical Wasm artifacts;
no feature subtraction or estimate substitutes for the baseline measurement.
The measured live heaps agree with the branch's baseline and merged library
checks: 368,600 and 379,232 bytes.

Counts use the actual Wasm type/function/global sections, including recursive
group members, via `benchmarks/web-platform/wasm-counts.py`. Baseline has
1,013 types / 4,973 defined functions / 1,530 globals; combined has
1,020 / 5,727 / 1,709: **+7 / +754 / +179**. Both import exactly 54 functions
and zero globals. The branches' local enabled/disabled type comparisons should
not be read as a zero-type comparison against main; the combined exact-main
comparison adds seven type definitions.

The runtime is 2,135,344 Wasm bytes, +375,047 (+21.31%). Adding the three
separate reports would predict +376,894; the merged image saves 1,847 bytes.
Separate live-heap deltas total 12,216 bytes, while combined adds 10,632
(+2.88%), saving 1,584 against that sum. Exception/EventTarget/AbortSignal
support, codec kernels, URL parser support and the clone kernel each have one
implementation. AbortSignal.timeout and timer globals share one scheduler;
message delivery and rejection notification share the task queue. Streams'
export/manifest cleanup applies to the merged URL/global kernels too, avoiding
repeated host export metadata. Independent lazy property descriptors and
executable implementations still cost space; lower allocation counts are not
claimed as lower RSS or compilation memory.

Warm measurements run after all test processes exited, pinned to CPU 16.
The page is `/data/ferro-agents/shared-bench/page.js`, default tiering. Fourteen
alternating pairs follow one warmup per binary, using separate private caches.
Compilation and cache warmup are excluded. RssAnon is sampled every 0.2 ms;
its peaks are lower bounds, not total process RSS or retained allocator capacity.
The one-minute load average was below one during the final measurement batches.
Empty-script wall times are perf's process elapsed time, with compilation cached.

| Metric | Baseline 88555121 | Combined | Difference |
| --- | ---: | ---: | ---: |
| Runtime Wasm bytes | 1,760,297 | 2,135,344 | +375,047 (+21.31%) |
| Precompiled runtime native .text bytes | 8,507,392 | 9,760,768 | +1,253,376 (+14.73%) |
| Canonical Wasm types | 1,013 | 1,020 | +7 |
| Defined Wasm functions | 4,973 | 5,727 | +754 |
| Wasm globals | 1,530 | 1,709 | +179 |
| Warm page instructions | 153,966,174 | 154,500,687.5 | +534,513.5 (+0.3472%) |
| Warm page faults (median) | 5,170 | 5,187.5 | +17.5 |
| Warm page major faults (median) | 0 | 0 | 0 |
| Sampled peak RssAnon KiB (median) | 18,358 | 18,420 | +62 |
| Empty native wall ms (median) | 6.799 | 6.565 | -0.234 |
| Empty native instructions | 32,576,111 | 33,106,656 | +530,545 (+1.63%) |
| Empty tiered wall ms (median) | 6.906 | 6.968 | +0.062 |
| Empty tiered instructions | 32,692,943 | 33,234,164 | +541,221 (+1.66%) |
| Empty live guest heap bytes after GC | 368,600 | 379,232 | +10,632 (+2.88%) |

Raw [presence visits](web-platform/presence.json),
[initial seven-pair repeat](web-platform/presence-initial.json),
[empty startup visits](web-platform/empty.json), and
[summary with binary hashes](web-platform/presence-summary.json) preserve the
measurements. The initial batch measured +0.3508% instructions. Its instruction
ranges and the final repeat agree on the added cost; the final candidate range
is 154,456,364–154,513,190 and baseline 153,951,465–153,985,197.
One initial baseline visit had a major fault; median major faults remain zero.
Wall times remain noisy; the lower native wall median is not evidence of a
speedup when its instruction count increases.

The separate rounded reports total +0.25%; their unrounded final values total
+0.2408%. **The measured combination is +0.3472%, not that arithmetic sum.**
Nearly the same absolute instruction delta occurs with an empty script. This
supports a fixed startup cost rather than a measured slowdown of page execution;
subtracting these small/noisy differences does not establish a page-body speedup.
Native text growth equals the three separate native-text deltas (to ELF page
rounding), while Wasm and empty heap are slightly smaller than their sums.
There is no duplicate installation or second serializer/scheduler/codec kernel.
The exact nonlinearity relative to three independent historical measurements
has not been attributed.

A qualitative 400-process startup sample per binary finds host metadata
deserialization, canonical type registration, function lookup and
native allocation among the prominent paths in both binaries. The kernel caps
sampling at 3,000 Hz; 4,409/4,495 samples are insufficient to assign the small
extra difference to one helper. [Profile summary](web-platform/startup-profile.json)
and raw data under target/web-platform/profile/ record that limitation.
A broader cold-runtime split or more compact/mapped host metadata is the next
profiling direction supported by the empty/page equality and these samples;
changing stream chunk algorithms would not address this measured presence cost.
No such architectural change was made here.

The allocation/retention review retained the branches' shared immutable strings,
zero-argument arrays, interval callbacks, promptly cleared pipe subscriptions,
weak port brands and drained/discarded transfer cleanup. The merged retention
unit checks pass. Queued stream chunks/messages and ignored tee branches remain
application-owned live data under the documented standard semantics; there is
no newly introduced global instance list or growing integration cache. The
layout identity suffix allocates only while optional layout recording is active,
not during ordinary page execution.

## Final validation

All required commands ran in foreground scopes with `MemoryMax=24G`,
`MemorySwapMax=0`, an explicit timeout and logs under target/web-platform/.
Agent build/test wrappers retain their host-wide slots and inner limits.
The full suites were run once; the expanded combined test and its focused
private-clone unit test were checked after adding the last clone-brand cases.

| Check | Timeout | Result | Log |
| --- | ---: | --- | --- |
| Fifteen per-group regressions, native / threshold 2 / inf | 1,200 s | 45/45 output comparisons pass | modes.log |
| Combined regression, native / threshold 2 / inf | 360 s | 3/3 pass; stdout matches pinned Node 24.16.0 | combined-final-modes.log, node-final.log |
| agent-cargo test --test js_regressions, default + unoptimized | 3,600 s | 1,578 passed, zero failed | js-regressions.log |
| agent-cargo test --lib -- --nocapture | 1,800 s | 531 passed, zero failed, 25 ignored | lib.log |
| agent-cargo test --test cli | 1,200 s | 22 passed, zero failed | cli.log |
| Threshold-2 corpus, CHECK_ENCODE=1 | 3,000 s | 1,578 cases, 129,601 interpreter entries, 8,500 compilations, zero failures (492.57 s) | corpus-2.log |
| Interpreter-only corpus, CHECK_ENCODE=1 | 3,000 s | 1,578 cases, 14,936,032 interpreter entries, zero compilations/failures (86.21 s) | corpus-inf.log |
| Exhaustive merged-option identities + private cloning | 180 s | 1 focused unit passed (1,944 option identities) | option-identity-final.log |
| Empty-runtime GC census, historical and merged Wasm | 300 s each | Both passed | heap/{baseline,candidate}/census.log |
| agents.py check --path . | 120 s | Passed | agent-check.log |

The corpus commands were exactly the requested
`OFFSCRIPT_TIER_THRESHOLD=2 OFFSCRIPT_CHECK_ENCODE=1 scripts/agent-cargo.sh test --lib -- tier0_js_corpus --ignored --nocapture`
and the same with threshold inf. No runner, adapter, protected ledger, gate or
agent script changed. No new Rust integration test binary was added. Downloaded
suite sources remain under target/; the added regression and shims are original.
No newly merged third-party source/test suite required removal. No Test262 suite,
Zoo gate, push, or external publication was performed. The runtime's fixed code
growth is explicit above; this is not a claim that the standalone output-size
gate's 2% budget passes.

## Fetch branch additions

`Headers` is available behind `web_headers` (tri-state: Script on, Browser and
Test262 off). Native Wasm, lazy configurable global, no host hook. See
[Fetch, files and forms](web-fetch.md) for API, guard, ownership and measurements.
Option identities now use u64; Headers occupies bits 32/33. Earlier tables above
describe the combined base, before this addition.

`Blob`, `File`, `URL.createObjectURL` and `URL.revokeObjectURL` are available
behind `web_blob` (same defaults), requiring codecs, Streams and URL. They use
native immutable part lists and no new host import. Bits 34/35 select this group.
The following paragraphs describe the subsequent completed groups.

FormData is lazy and controlled by `web_form_data` (Script on, Browser/Test262 off), depending on Blob/File, Streams, URL and codecs. It includes native multipart and URL-encoded codecs for the Body mixin. See [Fetch/files/forms](web-fetch.md).

Request/Response and Body are lazy under `web_fetch` (Script on; Browser/Test262 off), depending on Headers, FormData and the structured-clone option plus their dependencies. Native byte/MIME/form kernels back a captured-intrinsic compiled prelude. The default JavaScript transport uses one agent-wide `JAWSM.setFetchHandler`. It serves data and blob URLs internally and rejects HTTP(S) with TypeError when no handler is installed. Browser and worker embedders can select a private Rust transport with the fetch function’s realm ID and a local URL policy hook. The server runtime adds no Origin header. Network redirect following, cache/cookie/referrer policy and HTTP integrity verification belong to the handler; local integrity verification is unsupported. See [Fetch/files/forms](web-fetch.md) and [the transport contract](host-contract.md#server-fetch-transport-jawsmsetfetchhandler).

Server header semantics are the default: Request accepts caller header names,
Response preserves Set-Cookie, and fetched headers expose all transport-supplied
names while remaining immutable. `web_fetch_browser_rules: bool` (default false
in every variant, option bit 40) restores browser header filtering, no-cors
safelists, opaque manual redirects and the keepalive upload quota. See the
[server-policy audit](web-fetch.md#server-programs-own-their-http-messages-browser-secrecy-is-opt-in).

## Standalone feature selection

Standalone output previously rooted every lazy native installer from
`install_globals`, and both the library compiler and target API inserted the
Streams and Fetch preludes unconditionally. Wasm reachability consequently
retained their implementations even without an application reference. Lazy
*materialization* saves live objects, but does not remove those code roots.

`src/web_platform.rs` now owns standalone selection in one `groups!` table:

```rust
GroupName {
    names: ["PublicGlobal", "anotherGlobal"],
    deps: [OtherGroup],
    option: [existing_option = false],
    enabled: |options| options.existing_option,
    prelude: Some(|_, _| crate::new_group::SOURCE),
    kernel: "fs_web_new_group_",
    sources: [crate::new_group::SOURCE],
    native: ["fs_web_new_group_"],
    private: [Exceptions],
}
```

`names` contains public entry names, including supporting static entry names
such as Blob's `createObjectURL`/`revokeObjectURL`. An entry can add roots with
`"crypto" => [CryptoAlgorithms]`; these bits use the same sorted lookup and
eligibility/dependency closure, with no additional scan or selector. `deps` closes prerequisite
options before translation. `option` gives the existing field's disabled value
(`Some(false)` for a tri-state); an empty list represents a dependent sub-group
such as text streams. `enabled` tests eligibility against the original options.
`prelude` is either None or a function `(options, selected_mask) -> &'static str`;
it runs in table order. Optional `kernel` is an exclusively owned namespace for native functions,
globals and imports removed before __es aliases are registered. Optional
`sources` lists every trusted prelude variant, preserving native-code
stringification without another registration list. Add a row for new groups,
including WebAssembly when its implementation lands;
do not introduce another standalone insertion list. Row bits are compile-local
and distinct from the existing persistent option/cache bits. Fewer than 64 rows
are permitted. Native configuration continues to own private dependencies and
public exposure; table dependencies must not expose a private constructor.

The CLI/compiler and `target::Compiler::translate` select rows before adding
preludes, then remove unused native installers and implementations before the
module copy. Empty/primitive-console programs also avoid generating discarded
native web/codec instruction bodies. The optional console formatter is omitted
when only primitive direct `print` calls are reachable. URL/Pattern dependencies
force the normalizer; Fetch closes Headers, FormData, Blob, Streams, URL, codecs,
clone and abort prerequisites. Clone does not itself select Blob: its Blob
adapter is installed only when Blob is otherwise selected. Core queueMicrotask
and the job machinery retain their existing baseline implementation.

`typeof` and string-literal `in` references count. Unknown computed keys reuse
the existing feature-use proof; unsafe keys, source `this`, escaped global or
intrinsic aliases, reflection, eval/Function, with and dynamic import keep every
eligible row. Known global aliases are tracked across classic target scripts.
Multiple ES modules currently retain all rows because cross-module capability
flow is unproven. `translate_without_scripts` keeps its existing opaque baseline
and bypasses source-based selection. Shared/precompiled runtimes and unit/tiered
configuration remain unchanged; selection is independent of optimize_* passes.

This is intentionally a conservative first implementation. In particular,
ordinary constructor/method code using `this` still falls back to all groups.
The large-workload 2% size target is **not met**, and the Zoo gate still fails.
A bound-receiver/capability proof is needed before relaxing that fallback.
Direct eval already fails whole-program lowering on de890303; this change
retains all groups when analysis sees eval, but does not add a standalone eval
compiler. Eval continues to work through the shared-runtime path.

Pruning also exposed a source-descriptor bug: the original native-function
count ceased to be a prefix after functions were removed. Standalone source
placement now scans retained bodies instead of skipping that stale prefix;
native bodies contain no source-site placeholders. This preserves nested
function toString source and native-code stringification. Core Streams remove
the unused codec kernel before __es alias registration to avoid a dangling call.

The requested origin/main merge brought in `3f7dae8b` (including Compression
Streams and the startup/cache fixes). Compression now uses the same row,
requires core Streams, and has its prelude/native imports removed when absent.
Conflicts in backend, library, target and bundle prelude insertion kept the
central table; the new option/defaults, runtime source and native configuration
were retained. No other feature branch was merged.

## Standalone measurements (merged delivery)

Builds use agent-cargo.sh, the same optimized test262 Cargo profile (not the Test262 suite). Reference: 0b99f196; original main: de890303; fixed: this branch merged with 3f7dae8b, including compression and startup fixes. The minimal source is exactly `print(1);\n`, the gate's canonical program. Setup inputs are the shared-bench wl/zoo-richards.0.js and wl/app-objects.0.js. Raw Zoo inputs are the gate's pinned vendor/javascript-zoo/bench files. Binary and source SHA-256 values, all sizes and per-compile counters are in [sizes.json](../benchmarks/web-builtins/standalone-size-results/sizes.json).

| Program | 0b99f196 bytes | de890303 bytes | Fixed bytes | Fixed / old |
| --- | ---: | ---: | ---: | ---: |
| minimal | 1,076,548 | 1,594,628 | 1,036,213 | -3.75% |
| zoo-richards-setup | 1,579,695 | 2,089,444 | 2,097,871 | +32.80% |
| app-objects-setup | 2,492,274 | 3,000,823 | 3,009,218 | +20.74% |
| zoo-raytrace | 1,605,856 | 2,117,453 | 2,125,882 | +32.38% |
| zoo-richards | 1,571,176 | 2,082,015 | 2,090,444 | +33.05% |
| zoo-navier-stokes | 1,568,291 | 2,082,090 | 2,090,518 | +33.30% |
| zoo-deltablue | 1,592,756 | 2,104,166 | 2,112,595 | +32.64% |
| zoo-splay | 1,129,986 | 1,643,787 | 1,774,677 | +57.05% |
| zoo-crypto | 1,699,163 | 2,201,963 | 2,210,393 | +30.09% |

The minimal program meets the 2% target. The setup and Zoo programs still retain every row through conservative `this`, alias, constructor/reflection and computed-key handling. Their remaining approximately 0.52 MB is optional code/data that this proof cannot yet exclude; Splay additionally links the normalizer needed by the retained URL dependency. These larger results do **not** meet the requested target. Compression adds about 11 KB on that fallback path.

Each used probe is `print(typeof NAME);`. It executes the lazy getter and counts as a reference, including typeof-only cases. Older binaries do not provide every API, so these are compile-footprint comparisons, not equivalent API execution workloads. Fetch now carries its required URL normalizer even without an explicit URL name; this explains why its used footprint can exceed original main.

| Referenced group | 0b99f196 bytes | de890303 bytes | Fixed bytes | Fixed less empty |
| --- | ---: | ---: | ---: | ---: |
| codecs | 1,076,558 | 1,594,638 | 1,051,106 | 14,893 |
| exceptions | 1,076,606 | 1,594,638 | 1,041,653 | 5,440 |
| base64 | 1,076,590 | 1,594,638 | 1,042,453 | 6,240 |
| events | 1,076,594 | 1,594,638 | 1,052,694 | 16,481 |
| abort | 1,076,614 | 1,594,638 | 1,060,366 | 24,153 |
| clone | 1,076,614 | 1,594,638 | 1,046,360 | 10,147 |
| url | 1,076,590 | 1,717,100 | 1,323,242 | 287,029 |
| pattern | 1,076,602 | 2,019,451 | 1,639,900 | 603,687 |
| streams | 1,076,610 | 1,594,638 | 1,243,848 | 207,635 |
| text-streams | 1,076,618 | 1,594,638 | 1,267,760 | 231,547 |
| console | 1,076,558 | 1,594,638 | 1,040,034 | 3,821 |
| global-events | 1,076,558 | 1,594,638 | 1,059,848 | 23,635 |
| timers | 1,076,602 | 1,594,638 | 1,039,704 | 3,491 |
| performance | 1,076,606 | 1,594,638 | 1,054,739 | 18,526 |
| navigator | 1,076,602 | 1,594,638 | 1,037,748 | 1,535 |
| messaging | 1,076,610 | 1,594,638 | 1,064,957 | 28,744 |
| compression | 1,076,618 | 1,594,698 | 1,254,904 | 218,691 |
| headers | 1,076,598 | 1,594,638 | 1,045,501 | 9,288 |
| blob | 1,076,590 | 1,594,638 | 1,554,851 | 518,638 |
| form-data | 1,076,598 | 1,594,638 | 1,564,606 | 528,393 |
| fetch | 1,076,594 | 1,594,638 | 1,665,515 | 629,302 |

The compiler allocation review removed generation of discarded web/codec bodies for empty selections and prunes native groups before cloning the module. Selection retains no AST or cache beyond compilation; the alias graph has reverse edges and compile-local lifetime. Shared runtime live objects and instance queues are unchanged. The final gate below measures minimal compile RSS essentially at the old baseline, rather than the earlier exploratory run's +7%.

Full gate command, inside the required 24 GiB/no-swap scope with a 1,800 s timeout:

```sh
python3 scripts/perf-gate.py --offscript target/standalone-size/fixed-delivery --reference target/standalone-size/before-web --output target/standalone-size/gate-delivery.json
```

No budgets or gate code changed. The gate exits 1: 30 of 54 metrics fail (the six workloads' compile time, instructions, bytes, faults and compile RSS). Every printed metric follows; [gate.json](../benchmarks/web-builtins/standalone-size-results/gate.json) preserves raw samples/configuration and [gate.txt](../benchmarks/web-builtins/standalone-size-results/gate.txt) preserves stdout.

```text
ok   string-append.scaling                    4.00 ->         3.99 (-0.2%)
ok   minimal.compile_seconds                  0.38 ->         0.38 (-1.9%)
ok   minimal.compile_instructions     3,009,205,844.00 -> 3,019,661,652.00 (+0.3%)
ok   minimal.wasm_bytes               1,076,548.00 -> 1,036,213.00 (-3.7%)
ok   minimal.compile_page_faults         21,549.00 ->    21,473.00 (-0.4%)
ok   minimal.compile_peak_rss_kib       126,640.00 ->   126,848.00 (+0.2%)
ok   raytrace.instructions            889,481,004.50 -> 887,244,331.50 (-0.3%)
ok   raytrace.score                       6,105.00 ->     5,923.00 (-3.0%)
FAIL raytrace.compile_seconds                 0.46 ->         0.68 (+45.3%)
FAIL raytrace.compile_instructions    3,830,383,354.00 -> 5,532,562,508.00 (+44.4%)
FAIL raytrace.wasm_bytes              1,605,856.00 -> 2,125,882.00 (+32.4%)
FAIL raytrace.compile_page_faults        19,615.00 ->    26,220.00 (+33.7%)
FAIL raytrace.compile_peak_rss_kib      116,884.00 ->   151,112.00 (+29.3%)
ok   raytrace.run_peak_rss_kib           28,664.00 ->    32,788.00 (+14.4%)
ok   richards.instructions            677,163,748.50 -> 677,221,327.00 (+0.0%)
ok   richards.score                       3,131.00 ->     3,100.00 (-1.0%)
FAIL richards.compile_seconds                 0.50 ->         0.66 (+32.4%)
FAIL richards.compile_instructions    3,667,057,053.00 -> 5,366,775,008.00 (+46.4%)
FAIL richards.wasm_bytes              1,571,176.00 -> 2,090,444.00 (+33.0%)
FAIL richards.compile_page_faults        18,745.00 ->    25,971.00 (+38.5%)
FAIL richards.compile_peak_rss_kib      114,632.00 ->   149,720.00 (+30.6%)
ok   richards.run_peak_rss_kib           25,952.00 ->    30,596.00 (+17.9%)
ok   navier-stokes.instructions       1,640,518,380.50 -> 1,641,312,790.50 (+0.0%)
ok   navier-stokes.score                  6,651.00 ->     6,693.00 (+0.6%)
FAIL navier-stokes.compile_seconds            0.45 ->         0.69 (+52.9%)
FAIL navier-stokes.compile_instructions 3,705,299,132.00 -> 5,406,523,251.00 (+45.9%)
FAIL navier-stokes.wasm_bytes         1,568,291.00 -> 2,090,518.00 (+33.3%)
FAIL navier-stokes.compile_page_faults    18,961.00 ->    26,039.00 (+37.3%)
FAIL navier-stokes.compile_peak_rss_kib   115,088.00 ->   150,104.00 (+30.4%)
ok   navier-stokes.run_peak_rss_kib      26,544.00 ->    31,128.00 (+17.3%)
ok   deltablue.instructions           860,530,003.00 -> 859,462,786.00 (-0.1%)
ok   deltablue.score                      3,068.00 ->     3,074.00 (+0.2%)
FAIL deltablue.compile_seconds                0.46 ->         0.67 (+46.5%)
FAIL deltablue.compile_instructions   3,763,373,030.00 -> 5,463,821,999.00 (+45.2%)
FAIL deltablue.wasm_bytes             1,592,756.00 -> 2,112,595.00 (+32.6%)
FAIL deltablue.compile_page_faults       19,500.00 ->    26,184.00 (+34.3%)
FAIL deltablue.compile_peak_rss_kib     117,116.00 ->   151,052.00 (+29.0%)
ok   deltablue.run_peak_rss_kib          30,168.00 ->    34,744.00 (+15.2%)
ok   splay.instructions               664,563,140.00 -> 661,667,544.50 (-0.4%)
ok   splay.score                          5,168.00 ->     5,199.00 (+0.6%)
FAIL splay.compile_seconds                    0.41 ->         0.65 (+56.6%)
FAIL splay.compile_instructions       3,203,234,885.00 -> 5,191,051,481.00 (+62.1%)
FAIL splay.wasm_bytes                 1,129,986.00 -> 1,774,677.00 (+57.1%)
FAIL splay.compile_page_faults           23,487.00 ->    25,655.00 (+9.2%)
FAIL splay.compile_peak_rss_kib         133,856.00 ->   149,084.00 (+11.4%)
ok   splay.run_peak_rss_kib             267,116.00 ->   270,352.00 (+1.2%)
ok   crypto.instructions              848,137,048.00 -> 848,534,683.50 (+0.0%)
ok   crypto.score                         3,471.00 ->     3,402.00 (-2.0%)
FAIL crypto.compile_seconds                   0.53 ->         0.75 (+41.8%)
FAIL crypto.compile_instructions      4,261,532,587.00 -> 5,958,332,368.00 (+39.8%)
FAIL crypto.wasm_bytes                1,699,163.00 -> 2,210,393.00 (+30.1%)
FAIL crypto.compile_page_faults          21,354.00 ->    27,457.00 (+28.6%)
FAIL crypto.compile_peak_rss_kib        124,484.00 ->   155,104.00 (+24.6%)
ok   crypto.run_peak_rss_kib             29,652.00 ->    32,924.00 (+11.0%)
```


Minimal compile cross-check: three alternating samples per binary, pinned to CPUs 2,3 after the gate. Medians below; [minimal.json](../benchmarks/web-builtins/standalone-size-results/minimal.json) contains every sample. Wall time is process launch through perf completion; CPU time is child user+system time.

| Binary | CPU s | Wall s | Instructions | Page faults | Peak RSS KiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| 0b99f196 | 0.379598 | 0.381561 | 3,009,347,203 | 21,467 | 126,816 |
| de890303 | 0.596209 | 0.552304 | 4,911,599,895 | 25,041 | 145,252 |
| fixed | 0.377743 | 0.370739 | 3,019,268,072 | 21,454 | 128,604 |

## Standalone validation

Every final command ran in a foreground user scope with MemoryMax=24G, MemorySwapMax=0, an explicit timeout and a log under target/standalone-size/. The wrappers retained their own host-wide slots. Exploratory checks found six source-descriptor failures; after the prefix fix, the full regression suite passed. Checks were repeated after merging main and consolidating kernel/source registration.

| Final check | Timeout | Result | Log |
| --- | ---: | --- | --- |
| js_regressions, default + unoptimized | 1,800 s | 1,626 passed | js-regressions-delivery.log |
| Library | 900 s | 557 passed, 28 ignored | lib-delivery.log |
| CLI, including compile/run and size ceiling | 900 s | 26 passed | cli-delivery.log |
| 43 web/codec/combined/reachability regressions, native / threshold 2 / inf | 600 s | 129/129 passed | group-modes-delivery.log |
| agents.py check --path . | 120 s | Passed | agent-check.log |
| Performance gate, default budgets | 900 s | Failed: 30/54 metrics; full output above | gate-delivery.log |

The ten new reachability scripts have pinned Node 24.16.0 stdout. They cover isolated URL/Streams/Fetch/clone behavior, Unicode Fetch URL normalization, transfer and rejection, typeof-only and in-only references, computed global access, enumeration and implicit-global callbacks. The target API has an independent minimal size ceiling, and cross-script SDK/global aliases are checked. Compression was included in the final three-mode run after its main merge. No new Rust test binary, protected runner/gate change, third-party suite/source import, Test262 run, or push was made.

## Names policy for closed standalone programs

The earlier standalone measurements above describe the `conservative` policy
at e759facc. Whole-program compilation now defaults to `names`.

`JavascriptOptions::web_linking: WebLinking` has three values:
`Names` (default), `Conservative`, and `All`. The CLI spelling is
`offscript compile input.js --web-linking names|conservative|all -o out.wasm`.
The flag applies to whole-program JavaScript compilation, including checked
TypeScript compiled as JavaScript and bundled ES modules. A custom target uses
`Scripts::options(JavascriptOptions { web_linking: WebLinking::Names, ..Default::default() })`.
Existing per-group options still disable a group, including under `all`.
The policy is ignored by shared runtimes and units and does not change their
option/cache bits.

`names` scans every program script/module once over the existing checked AST.
It selects names seen as identifier references (including typeof), non-computed
property names (including object literals and destructuring keys), string
literals, and cooked template literals without substitutions. Names inside
comments, binding declarations alone and partial strings do not count. The
registry generates a compile-time sorted lookup table; each lookup uses binary
search, with no per-program name map, strings or cache. Dependencies close using
the existing original-option eligibility rules. `this`, global aliases, ordinary
reflection, with and runtime computed keys do not select rows on their own.
Direct eval/Function or potentially dynamic constructor calls, and imports whose
source is not statically visible, preserve all eligible rows. Literal dynamic
imports in a visible module graph are scanned with the other modules.

What the policy gives up:

a program that constructs a web global's name at run time (for example `globalThis["Readable" + "Stream"]`) finds it undefined in whole-program output; and enumerating the global object's own property names shows only the selected groups.

Neither affects programs running on the shared runtime (unit and tiered modes),
where every implemented, enabled group is present. Use `conservative` for the
previous capability/escape policy or `all` for the full configured surface.
`JAWSM` and `__es` are shared interop roots: their registry row keeps their
eligible web dependencies because those objects expose the groups' hooks.

The Crypto row selects `crypto`, `Crypto`, `CryptoKey` and `SubtleCrypto`
through the `web_crypto` option and `web-crypto` Cargo feature. Per-entry roots
(`"crypto" => [CryptoAlgorithms]`) select its algorithm prelude/kernel for the
service and key interfaces. A `Crypto` constructor reference retains its complete
constructor/prototype interface without the algorithm service; it cannot create
a branded instance. Both roots live in this same registry. Shared runtimes and
the `all` policy retain the full surface. Its host capability and private clone,
exception and codec dependencies are described in [Web Crypto](web-crypto.md).
The WebAssembly row still reserves `WebAssembly` as a disabled placeholder.
When that branch lands, fill in the existing row's option/disabled value,
eligibility predicate, dependencies, prelude, kernel and source variants. Do not add
another selection or insertion list. Root globals count for surfaces reached
through another object, such as crypto.subtle and navigator.userAgent.


### Avoiding compiler allocation costs

`native` lists a row's exclusively owned native function namespaces (fs_ names).
`kernel` namespaces also participate. `private` lists native implementation
prerequisites without enabling their public options: Streams retains abort,
abort retains events, and events retain exception support; messaging retains
its serializer and task queue. Pattern retains the private URL parser. A
nameless Task row represents shared internal task code. This is implementation
metadata, not a capability proof over the application.

The standalone generator now builds only selected/private native bodies,
retaining signatures until normal configuration removes unused declarations.
The most-specific namespace wins, so core Streams do not retain the text codec
adapter. A compiler-thread cell holds the bounded mask only during generation
and an RAII guard restores it. No cache, AST or per-instance state survives the
compile. Shared-runtime generation keeps its original full-body path.

The first names build already met every size/speed/instruction/fault check
against 0b99f196, but compile RSS was 6–8% higher for five workloads. Avoiding
those discarded bodies removed that regression. The final gate and measurements
below use this improvement; all final pre-web gate metrics pass.

### Names-policy sizes and compile cost

All binaries use agent-cargo.sh's optimized test262 Cargo profile with its normal features (not the Test262 suite). Columns are 0b99f196, de890303, the e759facc conservative fix merged with 3f7dae8b, and this names build. The landing reference is separately built at current origin/main 3f7dae8b. [sizes.json](../benchmarks/web-builtins/names-policy-results/sizes.json) records binary/source SHA-256 values and every sample. Generated inputs/Wasm stay in target/.

| Program / bytes | 0b99f196 | de890303 | Conservative | Names | Names / old |
| --- | ---: | ---: | ---: | ---: | ---: |
| minimal | 1,076,548 | 1,594,628 | 1,036,213 | 1,040,024 | -3.39% |
| zoo-richards-setup | 1,579,695 | 2,089,444 | 2,097,871 | 1,557,427 | -1.41% |
| app-objects-setup | 2,492,274 | 3,000,823 | 3,009,218 | 2,465,782 | -1.06% |
| zoo-raytrace | 1,605,856 | 2,117,453 | 2,125,882 | 1,586,082 | -1.23% |
| zoo-richards | 1,571,176 | 2,082,015 | 2,090,444 | 1,549,859 | -1.36% |
| zoo-navier-stokes | 1,568,291 | 2,082,090 | 2,090,518 | 1,550,533 | -1.13% |
| zoo-deltablue | 1,592,756 | 2,104,166 | 2,112,595 | 1,572,306 | -1.28% |
| zoo-splay | 1,129,986 | 1,643,787 | 1,774,677 | 1,111,770 | -1.61% |
| zoo-crypto | 1,699,163 | 2,201,963 | 2,210,393 | 1,671,074 | -1.65% |

Every requested program is smaller than 0b99f196, meeting the no-more-than-2%-growth target. Rows such as performance and timers are still carried when the benchmarks actually name them. The minimal names build is slightly larger than conservative because a direct print identifier selects Console, including its formatter; it remains below the old baseline.

Compile comparison: three alternating samples per binary, pinned to CPUs 4,5; table values are medians. The gate below independently measures instruction counts and minimum compile CPU time on CPUs 2,3.

| Program | Metric | 0b99f196 | de890303 | Conservative | Names | Names / conservative |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| minimal | CPU s | 0.332072 | 0.530828 | 0.330333 | 0.334516 | +1.27% |
| minimal | wall s | 0.324619 | 0.495384 | 0.323180 | 0.327396 | +1.30% |
| minimal | instructions | 3,009,282,524 | 4,912,137,650 | 3,019,315,133 | 3,031,465,565 | +0.40% |
| minimal | page faults | 21,561 | 24,705 | 21,443 | 21,627 | +0.86% |
| zoo-richards | CPU s | 0.376790 | 0.558776 | 0.572123 | 0.388831 | -32.04% |
| zoo-richards | wall s | 0.344512 | 0.513850 | 0.526353 | 0.355931 | -32.38% |
| zoo-richards | instructions | 3,666,844,767 | 5,323,277,126 | 5,365,811,186 | 3,735,774,494 | -30.38% |
| zoo-richards | page faults | 18,940 | 25,807 | 25,944 | 19,318 | -25.54% |
| zoo-richards-setup | CPU s | 0.401321 | 0.582776 | 0.579860 | 0.406719 | -29.86% |
| zoo-richards-setup | wall s | 0.379698 | 0.536633 | 0.534133 | 0.374147 | -29.95% |
| zoo-richards-setup | instructions | 3,695,393,902 | 5,350,681,311 | 5,394,667,561 | 3,764,658,599 | -30.22% |
| zoo-richards-setup | page faults | 19,090 | 25,929 | 26,117 | 19,548 | -25.15% |

The scan allocates no lookup state. Names mode also avoids the conservative alias graph and combined-script reparse. Native-body selection removes temporary instruction/locals allocations and copied module contents for unused implementations; it introduces no application execution work or retained instance roots. A one-group-at-a-time whole-module validation/execution test covers private dependencies. The isolated opt-out test checks all three policies; shared-runtime option identity bits remain equal across policies.

### Final gates, every printed metric

Both commands ran unchanged, with default budgets, in foreground 24 GiB/no-swap user scopes and 1,800 s timeouts. No gate/driver/budget was modified. The first exploratory pre-web run failed five compile-RSS rows; it prompted the native-body generation fix. Both final runs below pass all 54 metrics. Raw configuration and samples are in [gate-before.json](../benchmarks/web-builtins/names-policy-results/gate-before.json) and [gate-main.json](../benchmarks/web-builtins/names-policy-results/gate-main.json).

**0b99f196 reference**

```sh
python3 scripts/perf-gate.py --offscript target/web-names/names-final --reference target/standalone-size/before-web --output target/web-names/gate-before-final.json
```

```text
ok   string-append.scaling                    4.00 ->         3.99 (-0.2%)
ok   minimal.compile_seconds                  0.31 ->         0.32 (+2.3%)
ok   minimal.compile_instructions     3,009,175,175.00 -> 3,031,654,904.00 (+0.7%)
ok   minimal.wasm_bytes               1,076,548.00 -> 1,040,024.00 (-3.4%)
ok   minimal.compile_page_faults         21,558.00 ->    21,818.00 (+1.2%)
ok   minimal.compile_peak_rss_kib       126,500.00 ->   127,300.00 (+0.6%)
ok   raytrace.instructions            889,492,568.00 -> 882,702,743.00 (-0.8%)
ok   raytrace.score                       6,633.00 ->     6,600.00 (-0.5%)
ok   raytrace.compile_seconds                 0.38 ->         0.39 (+1.7%)
ok   raytrace.compile_instructions    3,830,176,347.00 -> 3,913,900,397.00 (+2.2%)
ok   raytrace.wasm_bytes              1,605,856.00 -> 1,586,082.00 (-1.2%)
ok   raytrace.compile_page_faults        19,599.00 ->    20,288.00 (+3.5%)
ok   raytrace.compile_peak_rss_kib      117,628.00 ->   121,776.00 (+3.5%)
ok   raytrace.run_peak_rss_kib           32,944.00 ->    32,396.00 (-1.7%)
ok   richards.instructions            677,158,385.00 -> 677,183,112.00 (+0.0%)
ok   richards.score                       3,350.00 ->     3,361.00 (+0.3%)
ok   richards.compile_seconds                 0.37 ->         0.38 (+2.6%)
ok   richards.compile_instructions    3,666,083,284.00 -> 3,735,521,475.00 (+1.9%)
ok   richards.wasm_bytes              1,571,176.00 -> 1,549,859.00 (-1.4%)
ok   richards.compile_page_faults        18,879.00 ->    19,077.00 (+1.0%)
ok   richards.compile_peak_rss_kib      114,760.00 ->   116,960.00 (+1.9%)
ok   richards.run_peak_rss_kib           30,208.00 ->    30,540.00 (+1.1%)
ok   navier-stokes.instructions       1,640,541,054.00 -> 1,640,591,078.50 (+0.0%)
ok   navier-stokes.score                  7,325.00 ->     7,325.00 (+0.0%)
ok   navier-stokes.compile_seconds            0.39 ->         0.38 (-2.2%)
ok   navier-stokes.compile_instructions 3,704,957,186.00 -> 3,774,809,839.00 (+1.9%)
ok   navier-stokes.wasm_bytes         1,568,291.00 -> 1,550,533.00 (-1.1%)
ok   navier-stokes.compile_page_faults    18,856.00 ->    19,247.00 (+2.1%)
ok   navier-stokes.compile_peak_rss_kib   114,916.00 ->   117,788.00 (+2.5%)
ok   navier-stokes.run_peak_rss_kib      31,280.00 ->    31,428.00 (+0.5%)
ok   deltablue.instructions           860,537,694.00 -> 859,199,700.50 (-0.2%)
ok   deltablue.score                      3,365.00 ->     3,329.00 (-1.1%)
ok   deltablue.compile_seconds                0.39 ->         0.40 (+3.3%)
ok   deltablue.compile_instructions   3,763,845,706.00 -> 3,845,961,055.00 (+2.2%)
ok   deltablue.wasm_bytes             1,592,756.00 -> 1,572,306.00 (-1.3%)
ok   deltablue.compile_page_faults       19,455.00 ->    20,149.00 (+3.6%)
ok   deltablue.compile_peak_rss_kib     116,224.00 ->   121,960.00 (+4.9%)
ok   deltablue.run_peak_rss_kib          34,368.00 ->    33,820.00 (-1.6%)
ok   splay.instructions               664,587,352.00 -> 661,666,997.50 (-0.4%)
ok   splay.score                          5,624.00 ->     5,550.00 (-1.3%)
ok   splay.compile_seconds                    0.35 ->         0.37 (+6.5%)
ok   splay.compile_instructions       3,203,385,103.00 -> 3,545,864,114.00 (+10.7%)
ok   splay.wasm_bytes                 1,129,986.00 -> 1,111,770.00 (-1.6%)
ok   splay.compile_page_faults           23,448.00 ->    18,713.00 (-20.2%)
ok   splay.compile_peak_rss_kib         133,884.00 ->   117,808.00 (-12.0%)
ok   splay.run_peak_rss_kib             270,100.00 ->   269,892.00 (-0.1%)
ok   crypto.instructions              848,163,559.00 -> 848,249,367.50 (+0.0%)
ok   crypto.score                         3,791.00 ->     3,620.00 (-4.5%)
ok   crypto.compile_seconds                   0.44 ->         0.46 (+3.9%)
ok   crypto.compile_instructions      4,261,540,111.00 -> 4,332,793,388.00 (+1.7%)
ok   crypto.wasm_bytes                1,699,163.00 -> 1,671,074.00 (-1.7%)
ok   crypto.compile_page_faults          21,476.00 ->    21,743.00 (+1.2%)
ok   crypto.compile_peak_rss_kib        124,572.00 ->   128,360.00 (+3.0%)
ok   crypto.run_peak_rss_kib             31,692.00 ->    31,720.00 (+0.1%)
```

**origin/main 3f7dae8b reference**

```sh
python3 scripts/perf-gate.py --offscript target/web-names/names-final --reference target/web-names/origin-main-3f7dae8b --output target/web-names/gate-main.json
```

```text
ok   string-append.scaling                    4.00 ->         3.99 (-0.2%)
ok   minimal.compile_seconds                  0.61 ->         0.36 (-40.6%)
ok   minimal.compile_instructions     4,945,164,006.00 -> 3,031,451,081.00 (-38.7%)
ok   minimal.wasm_bytes               1,605,612.00 -> 1,040,024.00 (-35.2%)
ok   minimal.compile_page_faults         24,841.00 ->    21,546.00 (-13.3%)
ok   minimal.compile_peak_rss_kib       145,816.00 ->   128,272.00 (-12.0%)
ok   raytrace.instructions            887,329,547.00 -> 882,704,122.50 (-0.5%)
ok   raytrace.score                       6,093.00 ->     6,197.00 (+1.7%)
ok   raytrace.compile_seconds                 0.63 ->         0.47 (-25.9%)
ok   raytrace.compile_instructions    5,521,339,000.00 -> 3,914,652,033.00 (-29.1%)
ok   raytrace.wasm_bytes              2,128,407.00 -> 1,586,082.00 (-25.5%)
ok   raytrace.compile_page_faults        26,376.00 ->    20,240.00 (-23.3%)
ok   raytrace.compile_peak_rss_kib      150,916.00 ->   122,396.00 (-18.9%)
ok   raytrace.run_peak_rss_kib           35,052.00 ->    31,608.00 (-9.8%)
ok   richards.instructions            677,212,601.50 -> 677,144,642.50 (-0.0%)
ok   richards.score                       3,255.00 ->     3,156.00 (-3.0%)
ok   richards.compile_seconds                 0.65 ->         0.43 (-34.3%)
ok   richards.compile_instructions    5,356,166,043.00 -> 3,735,132,658.00 (-30.3%)
ok   richards.wasm_bytes              2,092,969.00 -> 1,549,859.00 (-25.9%)
ok   richards.compile_page_faults        25,885.00 ->    19,263.00 (-25.6%)
ok   richards.compile_peak_rss_kib      149,588.00 ->   118,692.00 (-20.7%)
ok   richards.run_peak_rss_kib           33,000.00 ->    30,320.00 (-8.1%)
ok   navier-stokes.instructions       1,641,345,518.50 -> 1,640,570,602.50 (-0.0%)
ok   navier-stokes.score                  6,845.00 ->     6,947.00 (+1.5%)
ok   navier-stokes.compile_seconds            0.66 ->         0.47 (-29.0%)
ok   navier-stokes.compile_instructions 5,396,226,199.00 -> 3,774,396,205.00 (-30.1%)
ok   navier-stokes.wasm_bytes         2,093,042.00 -> 1,550,533.00 (-25.9%)
ok   navier-stokes.compile_page_faults    25,947.00 ->    19,500.00 (-24.8%)
ok   navier-stokes.compile_peak_rss_kib   149,740.00 ->   119,068.00 (-20.5%)
ok   navier-stokes.run_peak_rss_kib      34,836.00 ->    31,268.00 (-10.2%)
ok   deltablue.instructions           859,316,817.00 -> 859,197,369.50 (-0.0%)
ok   deltablue.score                      3,154.00 ->     3,124.00 (-1.0%)
ok   deltablue.compile_seconds                0.64 ->         0.45 (-28.8%)
ok   deltablue.compile_instructions   5,453,291,215.00 -> 3,846,458,922.00 (-29.5%)
ok   deltablue.wasm_bytes             2,115,120.00 -> 1,572,306.00 (-25.7%)
ok   deltablue.compile_page_faults       26,279.00 ->    20,063.00 (-23.7%)
ok   deltablue.compile_peak_rss_kib     151,024.00 ->   122,428.00 (-18.9%)
ok   deltablue.run_peak_rss_kib          37,004.00 ->    34,304.00 (-7.3%)
ok   splay.instructions               662,432,785.50 -> 661,667,244.00 (-0.1%)
ok   splay.score                          5,411.00 ->     5,509.00 (+1.8%)
ok   splay.compile_seconds                    0.63 ->         0.43 (-32.4%)
ok   splay.compile_instructions       5,166,017,262.00 -> 3,545,809,976.00 (-31.4%)
ok   splay.wasm_bytes                 1,654,739.00 -> 1,111,770.00 (-32.8%)
ok   splay.compile_page_faults           25,474.00 ->    18,768.00 (-26.3%)
ok   splay.compile_peak_rss_kib         148,640.00 ->   117,872.00 (-20.7%)
ok   splay.run_peak_rss_kib             273,244.00 ->   270,092.00 (-1.2%)
ok   crypto.instructions              848,574,304.50 -> 848,176,925.00 (-0.0%)
ok   crypto.score                         3,439.00 ->     3,378.00 (-1.8%)
ok   crypto.compile_seconds                   0.69 ->         0.53 (-24.1%)
ok   crypto.compile_instructions      5,946,017,289.00 -> 4,332,904,168.00 (-27.1%)
ok   crypto.wasm_bytes                2,212,915.00 -> 1,671,074.00 (-24.5%)
ok   crypto.compile_page_faults          27,504.00 ->    21,733.00 (-21.0%)
ok   crypto.compile_peak_rss_kib        154,892.00 ->   128,364.00 (-17.1%)
ok   crypto.run_peak_rss_kib             36,520.00 ->    31,700.00 (-13.2%)
```

### Final names-policy checks

| Check | Timeout | Result | target/web-names log |
| --- | ---: | --- | --- |
| js_regressions, default + unoptimized | 2,400 s | 1,628 passed | js-regressions.log |
| Library | 1,200 s | 560 passed, 28 ignored | lib.log |
| CLI, including both-policy/all-policy case matrix and two-module graph | 1,200 s | 27 passed | cli.log |
| 44 web/codec/reachability/combined/policy scripts, native / threshold 2 / inf | 1,200 s | 132 comparisons passed | group-modes.log |
| agents.py check --path . | 120 s | Passed | agent-check.log |

Every check uses scripts/agent-cargo.sh where applicable and a foreground scope capped at MemoryMax=24G, MemorySwapMax=0. The policy fixture runs under pinned Node 24.16.0 as a classic script using vm.runInThisContext; CLI tests extract each marked case into a separate closed program and explicitly assert the names-policy misses. The combined fixture has static references and therefore keeps the Node output under either policy and the shared runtime. No new Rust integration-test binary, protected script change, third-party test/source import, Test262 run or push was made.

The WebAssembly placeholder is now implemented by `src/web_assembly.rs` and its
native facade, through the registry row above. Its standalone roots include the
Fetch family for the streaming methods; all additions to the private Fetch
bridge remain in the WebAssembly group. The separate whole-program feature
selector has been removed. Script and Browser enable the lazy namespace;
Test262 disables it. See [web-assembly.md](web-assembly.md) for implemented
surface, feature/size limits, conformance and measurements, and
[host-contract.md](host-contract.md#engine-owned-webassembly-service) for the
requirements of a host that does not use the Rust host layer.

The Web Crypto/WebAssembly integration keeps `web_crypto` at option bit 44 and
`web_assembly` presence/value at bits 45/46. Both decode independently for native
facades and participate in runtime/cache identity. Rebuild precompiled runtimes.
