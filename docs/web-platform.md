# Integrated web platform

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
| URL, URLSearchParams | web_url | on / on / off | Existing normalizer service | Unicode 17 IDNA; seven Unicode 18 cases unsupported. No object-URL store. [URL](web-url.md). |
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
is also conditionally excluded from its oracle run: Ferroscript must reject it.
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
`FERROSCRIPT_TIER_THRESHOLD=2 FERROSCRIPT_CHECK_ENCODE=1 scripts/agent-cargo.sh test --lib -- tier0_js_corpus --ignored --nocapture`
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

Request/Response and Body are lazy under `web_fetch` (Script on; Browser/Test262 off), depending on Headers, FormData and the structured-clone option plus their dependencies. Native byte/MIME/form kernels back a captured-intrinsic compiled prelude. Fetch uses one optional per-realm `JAWSM.setFetchHandler` transport hook, with data:/blob: handled internally and HTTP(S) failing with TypeError when no handler is installed. The server runtime adds no Origin header. Network redirect following, cache/cookie/referrer policy and HTTP integrity verification belong to the handler; local integrity verification is unsupported. See [Fetch/files/forms](web-fetch.md) and [the transport contract](host-contract.md#server-fetch-transport-jawsmsetfetchhandler).

Server header semantics are the default: Request accepts caller header names,
Response preserves Set-Cookie, and fetched headers expose all transport-supplied
names while remaining immutable. `web_fetch_browser_rules: bool` (default false
in every variant, option bit 40) restores browser header filtering, no-cors
safelists, opaque manual redirects and the keepalive upload quota. See the
[server-policy audit](web-fetch.md#server-programs-own-their-http-messages-browser-secrecy-is-opt-in).
