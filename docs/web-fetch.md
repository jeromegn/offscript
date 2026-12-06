# Fetch, files and forms

The original implementation started at `3f28e4b7` and landed on main at
`a7789ecf`. The current server-policy correction is documented first; historical
implementation checkpoints follow. This is not a claim that the complete Fetch
standard is present.

## Server programs own their HTTP messages; browser secrecy is opt-in

The default is server semantics: a program owns both sides of its HTTP traffic.
Request/Response headers must not hide cookies or discard names on a browser's
behalf. `JavascriptOptions.web_fetch_browser_rules: bool` defaults to **false**
in every variant. Set it true to restore forbidden request/response header
filtering, request-no-cors header safelists, opaque manual redirects and the
browser's 64 KiB aggregate keepalive-upload quota. Immutable guards and header
syntax validation apply in both configurations. This switch adds no public JS
setter and is captured privately by the runtime. It is option bit 40, is serde
backward-compatible (missing means false), and participates in every existing
runtime/unit/lazy/layout/precompiled cache identity. Manifest version 18
invalidates earlier artifacts. The Browser variant still omits the Fetch group
by default; this switch supplies the listed rules, not a complete origin/CORS
security implementation.

Node 24.16.0 at the requested Nix path is the executable oracle. The original
`tests/js/web-fetch-server-headers.js` records the constructor/transport matrix;
its stdout is produced by Node. Native, threshold-2 and interpreter-only runs
compare that output. `web-fetch-browser-policy.js` also runs against both option
values through a configuration/identity unit check. No third-party source or
suite data was added to the tree.

| Case audited | Before this fix | Server default / Node oracle | Browser switch true / reason |
| --- | --- | --- | --- |
| Response init Set-Cookie/Set-Cookie2; append/set/delete | Discarded | Accepted and mutable | Forbidden names discarded; browser secrecy |
| Response.json supplied cookies | Discarded | Preserved; JSON content type still supplied | Forbidden names discarded |
| Request Cookie, Cookie2, Host, User-Agent, Referer, Content-Length, Origin, Connection, proxy-/sec- names, Set-Cookie/2 | Forbidden subset discarded (Set-Cookie2 already allowed) | All accepted; standard name/value normalization remains | Forbidden request names discarded |
| X-HTTP-Method/X-Method-Override/X-HTTP-Method-Override containing CONNECT/TRACE/TRACK | Discarded | Header values accepted | Forbidden overrides discarded |
| no-cors custom names, application/json, Range, long/unsafe safelist values | Filtered / Range removed | Preserved, including mutation and clone | CORS safelist/value limits remain |
| Mutable Request/Response clones | Retained restrictive guard | Independent lists preserve cookies and mutability | Restrictive guard retained |
| Multiple Set-Cookie values, including Expires commas | Storage order correct, Response/fetch visibility wrong | getSetCookie retains append order; get joins with comma-space; clone/set preserve independence | Same representation; restricted responses hide names |
| Fetched Set-Cookie/Set-Cookie2 and other handler headers | Basic filtering hid cookies | Every supplied header exposed; fetched clones preserve them | Basic forbidden-response filtering restored |
| Fetched headers, error()/redirect() factory headers and their clones | Immutable | Still immutable; append/set/delete throw TypeError | Same; immutability is API ownership, not browser secrecy |
| HTTP fetched type / URL | basic / normalized URL without fragment | Unchanged; Node agrees for cors/same-origin/no-cors | Same for normal responses |
| Manual network redirect | opaqueredirect, status 0, hidden headers/body | basic, real status/headers/body and original response URL | Original opaque behavior restored |
| redirect:error | TypeError | Unchanged; Node rejects too | Same |
| Caller Content-Length delivered to handler | Caller value discarded; computed length supplied | Supplied value unchanged at our hook; default only when absent. Node preserves Request headers but appends actual length at Dispatcher boundary | Forbidden user value removed, engine default supplied |
| Keepalive body above 64 KiB / aggregate quota | Fetch rejected | Accepted; Node accepts 64 KiB+1 and 1 MiB | Original browser quota retained |
| mode cors/same-origin/no-cors | Accepted and recorded | Unchanged; no browser-origin/CORS gate invented | Same constructor enums |
| mode navigate/invalid, or PATCH with no-cors | TypeError | Unchanged; Node rejects | Same constructor constraint |
| credentials omit/same-origin/include | Accepted/recorded; Cookie filtered | Values unchanged; explicitly supplied Cookie reaches handler even for omit | Header guard filters Cookie |
| credentials invalid | TypeError | Unchanged; Node rejects | Same |
| referrer empty/about:client/absolute cross-origin/data/userinfo URL | Accepted and stored | Unchanged; Node agrees | Same |
| Relative referrer, URL userinfo in Request URL | TypeError | Unchanged; Node rejects | Same |
| Referrer policies; explicit Referer with no-referrer | Stored policy, explicit header filtered | Policy still forwarded; explicit Referer preserved, as Node does | Forbidden explicit header filtered |
| only-if-cached without same-origin / with same-origin | Reject / accept | Unchanged; Node agrees | Same constructor invariant |
| GET or HEAD with body | TypeError | Unchanged; Node rejects | Same |
| Actual method CONNECT/TRACE/TRACK | TypeError | Unchanged; Node rejects too | Same; header override text does not change method |
| Stream body missing duplex / duplex full / duplex half | Reject / reject / accept | Unchanged; Node agrees | Same |
| Stream body with no-cors or keepalive | TypeError | Unchanged; Node rejects | Same constructor constraint |
| Invalid header name, NUL/CR/LF or non-ByteString values | TypeError | Unchanged; Node rejects | Same syntax validation |
| Duplicate Cookie joining in standalone Headers | Comma-space | **Kept comma-space per Fetch**, Node joins with semicolon-space | Same Fetch representation; not a browser protection rule |

The hook list remains the documented Headers **sorted-and-combined** order,
with Set-Cookie entries separate and their relative order retained. A supplied
value is not rewritten or filtered; automatic defaults only fill absent names.
This does not promise original spelling or cross-name insertion order, which
Headers itself normalizes. The Node dispatcher comparison has one transport
boundary distinction: Node accepts Host on Request but omits it from its custom
Dispatcher's headers object; our hook deliberately receives Host unchanged,
as the embedder contract requires. Tests assert the full list at our hook and
compare Node's public Request list, checking its remaining dispatcher values.
There is a second transport-boundary difference: Node's public Request keeps
Content-Length 999 with the body `abc`, but its Dispatcher receives `999, 3`.
Our hook preserves `999`, as its caller-header-preservation contract requires;
the transport remains responsible for validating framing. Tests explicitly
assert both observations, rather than treating this as agreement with Node.

Referrer policy, credentials/cookie storage, redirect following, HTTP framing
and network integrity remain transport-handler responsibilities. Node's HTTP
transport computes Referer from referrer/referrerPolicy when no explicit Referer
is given; our minimal hook forwards those fields for the handler to do so. No
Origin is generated, but an explicitly supplied Origin is preserved. Local URL
integrity hashing remains the pre-existing unsupported gap. Neither the Cookie
joining difference nor that gap was changed as part of this browser-policy fix.

The server policy is consistent with the documented
[Deno Fetch deviations](https://docs.deno.com/runtime/reference/web_platform_apis/)
(manual redirects expose basic responses) and
[Workers Request rules](https://developers.cloudflare.com/workers/runtime-apis/request/)
(few forbidden-header restrictions, explicitly allowing Cookie), and with
[Workers cookie response headers](https://developers.cloudflare.com/workers/runtime-apis/headers/).
The rows retaining constructor validation reflect the executable Node oracle;
they do not assume that all runtimes implement every optional init member.

The native policy is one immutable i32 global, with no new canonical Wasm type,
map, wrapper or host crossing. The server path skips rebuilding/refiltering an
already converted header list in Request/Response construction and avoids the
no-cors clone refilter. Mutable clones still copy list references for independence;
strings remain shared and immutable. Existing lazy installation is unchanged.
The diagnostic `js --web-fetch-browser-rules FILE.js` selects the same option;
the WPT shim's `--browser-rules` uses it. The shim normalizes display-only test
names to well-formed UTF-16 before logging; isolated-surrogate inputs remain
unchanged. This avoids the diagnostic runner's strict UTF-8 output decoding
rejecting a report label.

### Regression-fix validation (2026-11-14)

The Fetch-only conformance selection uses the same pinned checkout and prior
selection, plus headers-forbidden-override, headers-no-cors and header-setcookie:
35 distinct files, 626 registered assertions in each configuration. Its results:

| Configuration | Pass | Fail | Pending | Explicit skip registrations |
| --- | ---: | ---: | ---: | ---: |
| Server default | 527 | 99 | 0 | 23 |
| Browser rules enabled | 626 | 0 | 0 | 23 |

All 99 default failures are intentional browser restrictions: 72 method-override
forbidden-header assertions, 26 no-cors safelist assertions, and one assertion
that Response construction removes Set-Cookie. Enabling the switch makes all
99 pass, without changing the remaining 527. Skips retain the original network,
browser-environment and previously documented specification discrepancies;
this is not the complete Fetch WPT directory. The local JSON-fixture rewrite
also accepts relative parent-directory paths, allowing the no-cors dataset to
run without a server. Suite files and generated scripts/reports remain under
`target/`, with no third-party implementation or suite data committed.

Five original regression files (Headers, Request/Response, Fetch, server-header
audit and browser-policy fixture) pass in all three execution modes: native,
tiered with threshold 2, and interpreter-only with threshold infinity, 15 runs.
Expected stdout comes from the specified Node 24.16.0 binary. The browser-policy
fixture additionally runs with both JavascriptOptions configurations in the
library test, which checks the option identity and backward-compatible serde.

The full JavaScript check passes **1,594 cases from 797 scripts** with both
`default` and `unoptimized` compiler configurations. The full library check
passes **545 tests**, with **26 existing tests ignored** and no
failures; the new two-policy/identity test and Fetch body/signal/collection churn
checks pass. The CLI check passes **23 tests** and
`python3 scripts/agents.py check --path .` passes. Required checks run once each
in foreground, timed, memory-capped scopes; logs are under `target/fix-fetch-headers/checks/`. This fix's cost review
is structural: the original landing's presence and performance measurements
below were not remeasured for this correction.

Earlier checkpoint text below describes the original landing. This policy and
its audit table supersede the original choice to enforce browser secrecy on
server programs.

## Headers

`Headers` is implemented in native Wasm in `vendor/jawsm/src/wasm.rs` (`fs_web_hdr_*`).
There is no runtime prelude or host import for this class. This keeps validation,
normalization, comparisons, joining and copying inside Wasm, and avoids adding a
second representation of header bytes. `src/web_fetch.rs` supplies immutable name
metadata and selects inclusion.

All constructor forms, ByteString conversion, token validation, value whitespace
normalization, append/delete/get/getSetCookie/has/set, live forEach and the three
live iterators are implemented. Names are ASCII lowercase. Iteration sorts names
and combines values with comma-space, keeping individual Set-Cookie entries.
Methods, constructor, lazy global accessors and iterator next use the engine's
native function stringification. Construction supports subclasses.

The five guards are enforced by the private mutation algorithm: none, immutable,
request, request-no-cors, response. There is no public setter or exposed state.
With web_fetch_browser_rules enabled, request forbids reserved names, proxy-/sec-
names and forbidden method overrides; response forbids Set-Cookie/Set-Cookie2.
In that configuration no-cors enforces safelisted names, byte
constraints, combined-value limits and content-type essences, and removes
privileged Range headers after accepted changes. Standalone Headers use none.

`JavascriptOptions.web_headers: Option<bool>` selects Script on / Browser off
when None; Some overrides that default. Test262 always omits the group. The global
is configurable and assignable; either assignment or defineProperty replaces it
without materializing the intrinsic. No constructor, prototype, brand or instance
registry is allocated for an empty script; its lazy accessor descriptor remains.

Option identities, including manifests, runtime/unit/lazy caches, layout records
and portable precompiled targets, now use u64 rather than u32. All existing bits
keep their meaning; bits 32/33 encode Headers' tri-state choice. Manifest and layout
versions were advanced. Rebuild precompiled runtimes after updating.

### Costs and ownership

Each instance owns a sorted flat list of immutable name/value strings. Mutation
uses binary search; insertion shifts references, not string contents. Uppercase
names allocate one lowercase string; already-lowercase names reuse their string.
ByteStrings are validated in Wasm. Repeated-value joining sizes its result first
and copies each value once. `has` never joins values. `get` creates a combined
string only for repeated names. Iteration's combined list is materialized on first
use and cached until mutation. That cache is bounded by its instance's header
list, is invalidated on change, and retains no prior versions. Iterators retain
the owning Headers until exhausted. Deleted slots are cleared; oversized list
capacity is compacted below one-quarter occupancy. There is no global instance
list. The implementation adds zero struct types and eight function-signature type
definitions; it reuses the existing array, object, string and scope records.

Headers construction costs O(n²) reference moves for reverse-sorted distinct
names (binary search plus sorted insertion). HTTP header sets are usually small;
the ten-pair benchmark measures that ordinary case. Large bulk construction could
sort once; that is a future optimization, not a measured benefit claimed here.

### Validation and Node differences

The original `tests/js/web-headers.js` has stdout generated by Node 24.16.0 at the
specified Nix path. It passes native, threshold-2 and interpreter-only comparisons.
Native-code stringification and protection against overwritten primordials are
engine-only assertions with identical stdout: Node implements several methods in
JavaScript and its Headers calls replaceable String.prototype.toLowerCase.
Node also resumes an exhausted Headers iterator after insertion; Offscript
finishes it permanently, following Web IDL's iterator completion semantics.

The public WPT checkout is under `target/web-fetch/wpt`, revision
`711b2f791ae9eacbc921cdc16f6f2278c70e0fd1`. The original small harness is
`benchmarks/web-fetch/wpt.py`; no downloaded suite source is committed. Seven
standalone Headers files pass 75/75 assertions: basic, casing, combine, errors,
normalize, record, structure. Network/Request/Response-dependent header files
are deferred until those groups are implemented. This is a browser-free subset,
not certification against all WPT.

The implementation follows the [Fetch Standard](https://fetch.spec.whatwg.org/#headers-class)
and [Web IDL](https://webidl.spec.whatwg.org/#es-iterable).

## Running presence table

Baseline: binary built in this worktree at `3f28e4b7`, saved under
`target/web-fetch/baseline/offscript`. Both use the agent-cargo test262 build
profile; no Test262 tests are run. Presence uses the shared warm page, default
tiering, separate caches and CPU 16, with compilation excluded. Instructions
are primary. Page faults and sampled RssAnon are whole-process measurements;
RssAnon peaks are sampling lower bounds. Live guest heap follows forced GC.

Seven alternating pairs after warmup, one-minute load about 1.6. The earlier
independent seven-pair visit measured +0.0296% instructions; the final visit
measures +0.0207%. These small changes include host registration and metadata
costs, not just the two lazy global functions. They remain below the task's
0.2% page-instruction budget.

| Metric | Base 3f28e4b7 | With Headers | Delta |
| --- | ---: | ---: | ---: |
| Runtime Wasm bytes | 2,135,344 | 2,144,523 | +9,179 |
| Native .text bytes | 9,760,768 | 9,809,920 | +49,152 |
| Wasm type definitions | 1,020 | 1,028 | +8 |
| Warm page instructions | 154,505,715 | 154,537,711 | +31,996 (+0.0207%) |
| Page faults | 5,116 | 5,099 | -17 |
| Major faults | 0 | 0 | 0 |
| Sampled peak RssAnon KiB | 18,448 | 18,480 | +32 |
| Empty live guest bytes after GC | 379,232 | 379,728 | +496 |

The heap census executes each historical/current CLI's own empty-script unit
and runtime Wasm under the current host, then collects. It is not an enabled/
disabled estimate. The lazy descriptor adds 496 live bytes. Native .text is
ELF-section page-rounded. Lower fault counts are noisy and do not establish
an improvement. Raw counters are in [headers-presence.json](web-fetch/headers-presence.json).

The equivalent ten-pair `new Headers(pairs); get('j')` workload measures
62,496 instructions/operation in Offscript and 69,503 in Node (N=10,000 minus zero,
three samples, median, CPU 16). Offscript uses about 10.1% fewer instructions on this
workload. This includes allocation and collection; Node's process includes its
own JIT activity. The best measured loop times are 30 and 50 ms
for the full 10,000 operations; wall times are secondary on the shared host.
[Raw visits](web-fetch/headers-benchmark.json) include loads and output.

The initial full library run passed 532 tests, zero failures, 25 ignored; the
focused option/laziness test passed. The final required suite results will be
recorded at the branch's final checkpoint. No Test262 suite was run.

## Blob and File

Both classes use native Wasm algorithms (`fs_web_blob_*`), with no new runtime
prelude, host import or canonical struct type. Their data paths reuse the native
codec and buffer kernels. `JavascriptOptions.web_blob` is tri-state, defaulting
on in Script and off in Browser; Test262 always removes it. Disabling any of
`text_codecs`, `web_streams` or `web_url` removes Blob/File and the object-URL
methods as well. Those dependencies are explicit; no partially functioning
constructor is installed. Option bits 34/35 select this group.

Implemented: iterable parts with Web IDL conversions, copied BufferSources,
referenced immutable Blob parts, native/transparent endings (LF on this host),
MIME type normalization, size, slice with Clamp rounding and index normalization,
text/arrayBuffer/bytes promises, byte streams and BYOB reading, File name,
lastModified and webkitRelativePath, subclasses, native function reflection,
same-realm structured cloning, and URL.createObjectURL/revokeObjectURL.
Cloning shares immutable storage while returning fresh wrappers and preserving
File metadata and graph aliases. Messaging's private serializer uses the same
clone integration. User-defined expando properties do not become serialized
platform state.

A Blob owns a list of immutable descriptors (storage, offset, length).
Concatenation copies descriptor references and does not retain the child Blob
wrapper. Full-part slices reuse descriptors; boundary slices allocate descriptors
and share storage. **A small slice retains the whole backing storage of every
part it touches.** It does not retain untouched parts or the parent descriptor
list. No byte compaction is performed during slicing, so slicing copies no bytes.
BufferSource construction snapshots once. Reads create independent results.
Single-part text decoding reads immutable storage directly; multi-part text first
assembles bytes. UTF-8 encoding replaces lone surrogates. Read promises use a
native microtask and clear their bookkeeping roots before completion.

Default readers receive at most 64 KiB copied into fresh transfer buffers.
BYOB readers copy directly into the pending view and respond without an
intermediate chunk allocation. Empty BYOB streams explicitly respond after
closing. A private F64 cursor and tagged index/offset counters avoid number
boxes per pull and visit each descriptor once. A five-entry method cache is
initialized from the Streams metadata on first use, preserving intrinsic
methods when public prototypes are replaced. GC/linear and linear/GC copies
use existing bulk codec primitives. Cancel/close release the Blob and cursor references.
Wide GC word storage still uses the general native byte-copy fallback when
snapshotted; it does not cross the host boundary per byte.

Object URLs use a per-realm map, materialized on first create. IDs are UUID-shaped
v4 values from the same existing `offscript:js/random` source as Math.random,
using three draws per candidate, with a collision check. An entry retains its
Blob until revocation. Revocation strips the URL fragment, removes the value
immediately, and drops the map when empty; a unit test verifies that store root
is null after 100 create/revoke operations. Active URLs intentionally retain
their blobs. The current server environment uses an opaque origin (`blob:null/`).
No filesystem access or network hook is required for this group.

The WPT subset passes **338/338 assertions in 12 files**, covering both
constructors, endings, detached inputs, slicing, text, bytes, buffers, new-object
identity, Streams/BYOB and a MessagePort FrozenArray input. The original small
shim loads META resources from target/ and supplies testharness assertions;
its callback binding and format_value helpers were corrected while running
this selection. No upstream source was added to the repository. Newer
Blob.textStream, FileReader, DOM file controls and network upload tests are
outside this checkpoint.

Node 24.16.0 differs from the current specifications: it truncates slice
fractions instead of Clamp ties-to-even, retains fractional/infinite/out-of-range
lastModified values, accepts File(undefined, name), leaves lone CR unchanged
for native endings, and lacks webkitRelativePath. The common regression's stdout
comes from Node; separate engine-only assertions exercise these specified
behaviors. Both regressions pass native, threshold-2 and interpreter-only modes.
A Headers follow-up in this checkpoint adds explicit literal lengths when
comparing names, preventing short prefix names such as `set` from being treated
as `set-cookie`; the regression checks duplicate prefix names.

### Presence after Blob/File

Seven alternating warmed pairs, default page tiering, CPU 16; median instructions
are primary. This checkpoint includes the Headers correction. It adds nine more
function-signature type definitions, for 17 total above the exact base; it adds
no struct types. Imports remain 54 functions and zero globals.

| Metric | Base 3f28e4b7 | Headers + Blob/File | Delta |
| --- | ---: | ---: | ---: |
| Runtime Wasm bytes | 2,135,344 | 2,154,330 | +18,986 |
| Native .text bytes | 9,760,768 | 9,863,168 | +102,400 |
| Wasm type definitions | 1,020 | 1,037 | +17 |
| Warm page instructions | 154,501,763 | 154,649,769 | +148,006 (+0.0958%) |
| Page faults | 5,210 | 5,119 | -91 |
| Major faults | 0 | 0 | 0 |
| Sampled peak RssAnon KiB | 18,452 | 18,436 | -16 |
| Empty live guest heap bytes | 379,232 | 375,136 | -4,096 |

The exact historical/current empty-unit census measures the heap totals above.
The lower total is not attributed to Blob reducing memory: image/name layout
and sharing also change with additions. The reason for the reduction has not
been isolated. Fault and sampled RSS differences are noisy; they do not prove
resident-memory savings. Fixed native code grows even though constructors and
instances remain lazy. The measured instruction increase remains below the
0.2% task budget. [Raw presence](web-fetch/blob-presence.json).

The 1 MiB slice + arrayBuffer workload, N=128 minus zero, median of three
samples, measures 158,282 instructions/operation versus Node's 1,154,360
(about 86.3% fewer). Construction of the original 1 MiB Blob is in both the
work and zero controls. Both engines allocate independent read results.
This is a workload result, not an isolated memcpy measurement; allocator,
promise and collection costs remain included. [Raw benchmark](web-fetch/blob-benchmark.json).

## Scope

All five requested public class groups are present. Fetch's networking boundary
and remaining conformance gaps are described in the final checkpoint below.
The class groups need no additional host hook; HTTP(S) uses the single optional
transport handler documented in [the host contract](host-contract.md#server-fetch-transport-jawsmsetfetchhandler).
Globals are writable/configurable. Use the corresponding web_headers/web_blob/
web_form_data/web_fetch option to remove a group and rebuild matching runtime
artifacts; disabling a dependency removes its dependents.

## Blob follow-up checkpoint

The low-level backend can omit the Streams prelude entirely. Blob inclusion now
checks that dependency is actually present, avoiding unresolved references in
those internal compiler fixtures. The five resulting library failures were fixed;
the full library repeat passed 533 tests (25 ignored). The main shipping runtime
was unchanged by that configuration fix. Subsequent allocation review added
direct BYOB writes and the cursor/method cache described above. Regressions now
cover a 1 MiB stream, offset BYOB views, empty BYOB completion and isolation. Both
class regressions pass native / threshold 2 / inf / whole-module comparisons.
Private part lists and header-list caches have null prototypes, so shared data
does not retain an unrelated realm through an internal Array prototype.

The follow-up presence measurement, seven alternating pairs after warmup: 

| Metric | Base 3f28e4b7 | Headers + Blob/File follow-up |
| --- | ---: | ---: |
| Runtime Wasm bytes | 2,135,344 | 2,154,951 |
| Native .text bytes | 9,760,768 | 9,867,264 |
| Wasm type definitions | 1,020 | 1,037 |
| Warm page instructions | 154,506,716 | 154,645,082 (+0.0896%) |
| Page faults | 5,092 | 5,100 |
| Sampled peak RssAnon KiB | 18,420 | 18,468 |
| Empty live guest heap bytes | 379,232 | 376,000 |

Zero major faults in both medians. No additional type definitions were needed
for the direct BYOB path. The same binary's repeated N-minus-zero benchmarks
measure Headers ten pairs + get at 62,499 instructions versus Node 67,456
(7.3% fewer), and 1 MiB Blob slice + arrayBuffer at 158,294 versus Node 1,199,490
(86.8% fewer). Node's JIT activity remains included; these are the specified
workloads with N=10,000 and N=128, not isolated or steady-state kernel timings.
Raw follow-up records are under docs/web-fetch/*-followup.json. Materialized
Blob reads are bounded by the engine's 2,147,483,647-byte buffer limit; virtual
Blob sizes beyond Number's exact integer range have not been validated.

## FormData checkpoint

`web_form_data: Option<bool>` defaults on for Script and off for Browser and
Test262. It depends on Blob/File (and therefore URL, Streams and codecs);
disabling a dependency removes FormData too. It participates in every runtime
and precompiled-cache identity. The constructor and native prototypes are lazy.

The native public API implements string and Blob/File entries, USVString entry
names and filenames, append/set/delete/get/getAll/has, live forEach and iterable
entries/keys/values. Blob entries become Files named `blob`; existing Files retain
identity unless a filename is specified. Explicit undefined filename preserves
the File. A non-undefined form argument throws TypeError; submitter is ignored
when form is undefined. Structured cloning a FormData throws DataCloneError.
Private entry arrays have null prototypes, clear removed slots and shrink when
capacity exceeds 64 cells and four times their live length.

Multipart encoding/parsing is native Wasm. Encoding normalizes field/name line
endings and escapes CR, LF and quote in disposition parameters. File bytes remain
immutable descriptors until materialization. Boundaries use three calls to the
same existing host randomness source as Math.random, with a fixed prefix and
128 generated hex bits; this is not a cryptographic randomness guarantee. Parsing
supports quoted boundary/parameter values, folded part headers and UTF-8 fields;
file entries share the owned input bytes. A small file part of an input larger
than 1 MiB is copied if it is below one quarter of that input, limiting accidental
retention to four times the part size (or a 1 MiB input). URL-encoded parsing uses
the native URLSearchParams parser and UTF-8 replacement decoding without removing
an initial BOM. There is no DOM/form constructor implementation. Codecs are
private until the Body mixin exposes them.

The original class regression matches Node 24.16.0. Nine browser-free
`xhr/formdata/*.any.js` files pass 40/40 registered tests. A native codec test
round-trips normalized names/values and a 1 MiB file and checks URL-encoded
UTF-8 replacement, duplicate names and initial BOM preservation. This is a
selected harness subset, not the full browser WPT suite.

The initial FormData checkpoint added 21 cumulative function signatures and cost
+0.172% page instructions. Signature review then changed helper boundaries to
reuse existing function types, with typed casts inside the helpers and argument
orders matching existing signatures. Data representations and public behavior
are unchanged. This removes 19 canonical function types, measured at about
208,000 fewer page instructions. All three class regressions pass in native,
threshold-2 and interpreter-only modes after this change; the native codec test
also passes. There are **two** cumulative added function types and no added
struct/array types. The full library visit before signature sharing passed
534 tests, with 25 ignored.

| Metric | Base 3f28e4b7 | Headers + Blob/File + FormData |
| --- | ---: | ---: |
| Runtime Wasm bytes | 2,135,344 | 2,165,267 |
| Native .text bytes | 9,760,768 | 9,916,416 |
| Wasm type definitions | 1,020 | 1,022 |
| Warm page instructions | 154,499,843 | 154,555,035 (+0.0357%) |
| Page faults | 5,089 | 5,061 |
| Major faults | 0 | 0 |
| Sampled peak RssAnon KiB | 18,408 | 18,404 |

Seven alternating warmed visits, CPU 16, 0.2 ms RSS sampling. Lower faults/RSS
are noise, not claimed savings. Raw records: `form-presence.json` (before
signature sharing), `form-presence-shared.json` (after). The code size rises by
141 bytes while startup type registration drops substantially; allocation
traffic alone would not have revealed this cost.

The matching CLI empty-script runtime/unit census reports **375,824 live guest bytes** after GC, versus the base 379,232. This difference is not attributed to lower API memory use; code/name layout and sharing change as well. The lazy-state test confirms all FormData constructor/prototype/brand/string-cache roots remain absent after an empty script.

## Request, Response and Body checkpoint

`web_fetch: Option<bool>` covers Request, Response, Body and fetch together. Its
Script default is on; Browser and Test262 defaults are off. Headers, FormData and the structured-clone option
(and their Blob, URL, codecs and Streams dependencies) are required. Disabling
any dependency removes the dependent group. This applies to linked runtimes,
whole modules, module bundles and custom targets; every option is in runtime,
layout and precompiled identities.

Request/Response are class-shaped state machines in `src/web_fetch.js`, compiled
with the shared runtime, recognized as native source and lazily initialized.
All native validation, UTF-8, buffer copying, MIME parsing and multipart work is
in `fs_web_fetch_*` Wasm helpers. The prelude captures its intrinsics before user
code. It uses intrinsic promise operations, private original stream operations,
private state and native header operations instead of replaceable public
methods. Constructors, methods, factories and getters stringify as native
functions. Getters and fetch are nonconstructible. Platform branding works
across realms; structuredClone rejects Request and Response.

All non-DOM Request init members are converted in dictionary order, including
method normalization/forbidden methods, modes, referrer policy, cache,
credentials, redirect, integrity metadata, keepalive, duplex, signal and headers.
Unknown enum values throw. GET/HEAD bodies, non-safelisted no-cors methods,
invalid window/signal, URL credentials, relative URLs without an embedder base,
and stream bodies without `duplex: "half"` are rejected. Signals follow with
existing weak AbortSignal links. This runtime has no browser origin/base URL;
referrer URL parsing consequently requires an absolute URL or about:client.

Response includes status/statusText validation, null-body statuses, factories
error/redirect/json, read-only attributes, headers and cloning. Status values
use Web IDL unsigned-short conversion followed by the Fetch status range check.
Factories use the intrinsic class even when globals are replaced. Error and
redirect factory headers are immutable. Header guards remain private.

Body supports text/json/bytes/arrayBuffer/blob/formData and a stable ReadableStream
body, with disturbed and locked checks and stream teeing. Exposed streams clone
chunks for the second Fetch branch through the native structured-clone kernel;
ordinary ReadableStream.tee keeps its existing identity rules. The private
Streams read-all bridge avoids promise assimilation of internal read records,
uses the default reader and retains the reader lock as Fetch requires. Stream
errors preserve their reason. All chunks must be Uint8Array. Known byte sources
remain compact until body access; their clones share immutable sources.
`Response(string).text()` is direct USVString conversion and BOM handling;
flat Latin-1 strings need no surrogate scan. String arrayBuffer/bytes reads
encode directly into the output buffer. BufferSources snapshot once on input
and copy once for independent read results. A stream read snapshots chunks and
then materializes a contiguous result: those two copies remain. MIME extraction
handles combined values, quoted parameters, duplicates and charset carry-forward.

The original regression matches Node in native, threshold-2 and interpreter
modes. The first broader WPT selection passes constructors, factories, headers,
MIME types, body conversions, stream errors/chunks, argument conversion and
broken-then tampering tests. The clone selection passes 19 tests, skipping two
network-server tests. One suite case expects an empty FormData to encode to an
empty string; both this implementation and Node encode the required closing
multipart delimiter. It is recorded separately as a suite/spec discrepancy.
Constructor signal/body churn and lazy/dependency identity tests pass.

The first Body image measured +0.240% page instructions, exceeding the budget.
A temporary hardware-counter diagnostic (removed after use) attributed increases
of about 187k to runtime native loading, 223k to instantiation and 40k to module
release; top-level empty-script work rose only about 22k. Those diagnostic phase
counts use the same host to load the historical/current images, exclude the
observer's output and are not substitutes for paired process counters.

Body's public mixin functions now use native shells and one private dispatcher,
reducing duplicate prelude wrappers. Immutable primitive cache globals are no
longer host exports or offered imports. Script units define equivalent immutable
Number/String primitives locally when needed. This preserves primitive value
semantics and the hot global-read path; cache cells are implementation storage,
not public embedding APIs. The cleanup removes unused export/linker metadata,
with no change to native text size. Class regressions and cross-realm branding,
option removal and signal/body churn checks pass after the change. Following
three GC/drain cleanup cycles, 1,000 and 10,000 discarded Request/Response pairs
both retain 434,912 live guest bytes with a live parent signal.

| Metric | Base 3f28e4b7 | Through Request/Response/Body |
| --- | ---: | ---: |
| Runtime Wasm bytes | 2,135,344 | 2,185,622 |
| Native .text bytes | 9,760,768 | 10,166,272 |
| Wasm type definitions | 1,020 | 1,022 |
| Warm page instructions | 154,497,125 | 154,588,512 (+0.0592%) |
| Page faults | 5,090 | 5,101 |
| Major faults | 0 | 0 |
| Sampled peak RssAnon KiB | 18,432 | 18,396 |

Seven alternating warmed visits. This group adds zero type definitions; the
two cumulative additions remain function signatures. Raw initial and final
presence records are `body-presence.json` and `body-presence-private.json`.
Lower sampled RSS is not claimed as resident-memory savings. The prior empty
CLI census before export cleanup measured 380,400 bytes; the repeat is below.

The specified Node comparisons, N-minus-zero median of three CPU-16 instruction
counts, before the final shell/export cleanup:

| Workload | N | Offscript instructions/op | Node instructions/op |
| --- | ---: | ---: | ---: |
| new Response(1 KiB string).text() | 10,000 | 21,218 | 112,572 |
| new Request(URL, method/headers/1 KiB body) | 10,000 | 72,606 | 163,403 |
| response.json(), 1 KiB | 5,000 | 48,112 | 143,391 |
| response.json(), 1 MiB | 32 | 24,169,122 | 38,137,930 |
| Multipart encode/parse, one 1 MiB file | 32 | 1,011,705 | 6,409,213 |

Raw visits include load, outputs and every sample in the corresponding
`*-benchmark.json`. Node's JIT and both engines' allocation/GC work are included;
these are equivalent application workloads, not isolated conversion kernels.

The final Body checkpoint selects 147 WPT tests across 16 files: 147 pass, no failures or pending tests, with three explicit skips (two network/base-URL cases and the empty-FormData discrepancy). The exact current CLI empty-script heap census is **380,440 bytes**.

## Fetch checkpoint

Fetch's class/control algorithms are part of the same compiled, native-marked
prelude as Request/Response. URL processing, percent/base64 decoding, blob ranges,
header filtering, validation, copying and weak bookkeeping are native Wasm.
The default JavaScript transport adds no Wasm struct/array type or host import.
HTTP(S) uses `JAWSM.setFetchHandler` or the opt-in [realm-aware Rust transport](host-fetch.md).
The JavaScript record shapes and responsibilities are in [the host contract](host-contract.md#server-fetch-transport-jawsmsetfetchhandler).

On the JavaScript transport path, the runtime constructs a Request with the intrinsic constructor, checks aborts,
blocked ports and keepalive quota, supplies default headers, transfers a request
byte stream to the handler, validates its result and creates a basic Response
with immutable headers (unfiltered by name in server mode). Both streaming directions use captured original
Streams operations. Invalid results/handler rejection become TypeError; abort
reasons remain exact, including errors, objects and primitive reasons. Abort
before dispatch synchronously cancels a supplied stream body. A private cancel
operation also handles an upload already locked by its consumer. Aborting after
headers errors the response body and releases native payload roots. Caller
changes to public Promise, Array, stream and AbortSignal methods do not replace
these operations. Fetch's private dispatcher is returned only once at bootstrap,
removed from `__es`, and never exposed through JAWSM; opaque native Fetch brands
also prevent reading or forging private header/body state through Streams state.

Data URLs implement UTF-8 percent decoding, forgiving base64, MIME parsing and
serialization, default US-ASCII content type and HEAD's null body. Blob URLs
resolve the per-realm store, require GET, support the standard's single-range
algorithm and return size/type/range headers. They retain immutable parts; revoke
removes the store root without invalidating an accepted response. A private Blob
wrapper lets abort discard bytes without mutating the user's Blob. Malformed or
revoked URLs reject. No Origin header is added: this is the explicit server
runtime deviation required by WinterTC.

With browser rules enabled, manual redirects produce opaqueredirect responses
(status 0, empty headers, null body). The server default preserves the real
response; redirect:error rejects a redirect in both configurations. **The handler follows network
redirects**, including limits and method/body/header rewriting, and returns the
final URL and redirected flag. Cache, cookie/credentials, referrer policy and
HTTP integrity verification are also handler responsibilities. This runtime has
no DNS, sockets, TLS, browser origin, service workers, HTTP cache or cookie jar.
Other schemes, including file:, reject. Nonempty integrity metadata on data:/blob:
currently rejects with TypeError: local integrity hashing is not implemented.
Integrity is converted as DOMString, preserving isolated UTF-16 surrogates.
Consequently this checkpoint does not claim complete Fetch conformance or a
fully self-contained network implementation.

### Lifetime and remaining costs

A fetch cell owns its abort token and only the current stage's state. The
handler-promise reactions capture that cell through isolated factories; they do
not capture the original Request or input arguments. Success, error, abort,
EOF and cancel detach abort registrations and release payloads, upload roots,
controllers and readers. Handler promises that remain pending after abort retain
only the cleared cell, not the request payload. Concurrent keepalive bodies have
a per-realm 64 KiB aggregate quota. Known response bytes remain compact and read
directly until body access; no stream is required for a known-byte text read.

An initial JavaScript FinalizationRegistry prototype retained slot capacity
proportional to a burst's peak registrations. The final implementation uses the
existing native weak-sentinel mechanism instead: a shared identity anchors each
sentinel on its Response/stream, and a shrinkable native map owns the cell and
its realm's cleanup callback. It drops its entire backing map when empty.
The same watcher identity is reused and serial IDs do not retain entries.
Completed responses remove their watches immediately. GC notices are drained
through existing weak host support and microtask checkpoints, without a new
embedder hook. An unread discarded Response or unlocked exposed body can then
release its abort registration even while the original signal remains live.
An externally held reader protects the stream after the Response is collected;
releaseLock rechecks cleanup. A dedicated collection/read test covers that case.

The current native churn check runs 1,000 and 10,000 discarded 4 KiB responses
with a live parent signal. After five GC/drain cycles both counts retain 440,568
live bytes without body access, and 492,032 with body access. Constructor churn
retains 433,888 bytes after both 1,000 and 10,000 iterations. These are guest live
heap measurements, not resident RSS. They exclude host allocations and retained
linear-buffer capacity. Final checks repeat these measurements.

Active readers, unfinished source promises and slow tee branches retain data as
required by Streams. The existing tee graph can retain its branches through the
source reader's closed reaction while an abort registration remains live;
unconsumed cloned responses should be consumed/canceled or aborted. Removing
that ownership cycle needs a broader Streams lifetime change, rather than a
strong-target WeakRef (this engine's WeakRef is permitted to retain its target).
Blob slices still retain their touched parent parts as described above. Generic
stream-to-byte consumption snapshots each chunk and later copies to a contiguous
result; the known-byte path avoids those copies.

### Fetch validation and specification differences

The original fetch regression runs against Node and this engine in all three
execution modes. It covers local URLs, ranges, revocation, cloning, native source,
private state, no-handler failure, 1 KiB/1 MiB echo, handler records, guards,
pre/during/post-header abort, upload cancellation, stream errors/clone, blocked
ports, manual/error redirects and keepalive limits. Node's documented custom
Dispatcher interface drives its real fetch through an original in-process echo,
without sockets or third-party implementation code.

The browser-free WPT shim can now install an original deterministic JSON
responder. For the selected abort files it substitutes absolute URLs for their
relative resource URLs and supplies host/location fixture values; test algorithms
are unchanged. Tests needing a real server's connection state, browser origins,
HTTP caches or timing remain skipped. The suite checkout stays under target/.
Local scheme tests include data:, blob:, about:, JSON and BYOB body reads.

The suite's invalid Blob MIME case expects an empty Content-Type, but the Blob
scheme algorithm uses Blob.type directly: both this runtime and Node return
"invalid". An empty FormData text case similarly expects no bytes, while the
multipart encoder must emit its closing delimiter. One abort test expects
AbortError from a second text read after the first has disturbed the body; the
current consume-body algorithm instead requires TypeError for an unusable body.
Those three suite/spec discrepancies are recorded as skips, not passes. Node's
data-URL abort path can throw an internal error after completion; this runtime
uses the standard body-error behavior. The original landing differed from Node on Set-Cookie exposure and manual
redirect filtering; the server-policy fix above removes those differences.

The references used are the [Fetch Standard](https://fetch.spec.whatwg.org/),
[File API](https://w3c.github.io/FileAPI/), [XHR](https://xhr.spec.whatwg.org/) and
[WinterTC common API list](https://min-common-api.proposal.wintertc.org/).

### Final Node comparison

N-minus-zero instruction counts, median of three warmed visits, pinned to CPU 16.
Compilation/setup is removed by the zero-work control. Both engines' promise,
allocation and GC work is included. Node is 24.16.0 from the requested Nix path.
The original drivers and measurement script are in benchmarks/web-fetch/;
raw visits with loads and output are in docs/web-fetch/*-final-benchmark.json.

| Equivalent workload | N | Offscript instructions/op | Node instructions/op |
| --- | ---: | ---: | ---: |
| Headers, ten pairs plus get | 10,000 | 63,368 | 68,168 |
| Response string text, 1 KiB | 10,000 | 23,447 | 112,434 |
| Request method/headers/body | 10,000 | 73,665 | 165,962 |
| Response JSON, 1 KiB | 5,000 | 50,167 | 141,235 |
| Response JSON, 1 MiB | 32 | 24,170,555 | 37,876,768 |
| Blob 1 MiB slice + arrayBuffer | 128 | 159,121 | 1,188,868 |
| Multipart encode/parse, 1 MiB file | 32 | 1,010,777 | 6,207,950 |
| Hook echo fetch + text, 1 KiB | 3,000 | 309,779 | 930,007 |
| Hook echo fetch + text, 1 MiB | 64 | 3,685,058 | 32,647,842 |

These final-image measurements include abort-upload, DOMString, metadata and
completed-bookkeeping changes. Node's custom Dispatcher includes its JavaScript transport adapter, as
does Offscript's handler; this measures an application round trip, not network
performance. The adapters differ because their host interfaces differ. No
wall-clock speed claim is inferred from instruction ratios on the shared host.

### Runtime metadata size review

The first final image was about 2,224,000 bytes of runtime Wasm, exceeding the normal 2%
output-growth gate even though its instruction cost met the task budget. The
name-section breakdown showed about 48 KiB of global debug names, in addition
to public global export names and the manifest's complete global metadata.
Wasmtime does not use these custom debug names at execution time. Runtime and
whole-program images now omit global/data debug-name subsections by default;
function, type and field names remain for backtraces/disassembly. Script units
retain their global names for relocation diagnostics. `OFFSCRIPT_WASM_NAMES=all`
restores every name, with the existing separate cache identity. Runtime manifest
version 17 forces a fresh artifact. Executable code, global exports, layouts and
reflection are unchanged. The name-section test checks the retained subsections,
and the final full library/CLI/JavaScript checks cover the emission paths.

This saves about 48 KiB from the runtime Wasm; it is a metadata size reduction,
not a claim of lower guest heap or native .text. Final measurements below include
it. Keepalive quota is released when the handler settles its upload/headers stage,
so unread response bytes do not consume request-upload quota.

### Final presence table

Seven alternating warmed page visits against the exact 3f28e4b7 binary, tiered
mode with its default threshold, CPU 16 and 0.2 ms RssAnon sampling. Compilation
is excluded. The full raw record is docs/web-fetch/fetch-presence.json.

| Metric | Base 3f28e4b7 | Through all five groups |
| --- | ---: | ---: |
| Runtime Wasm bytes | 2,135,344 | 2,177,573 (+1.978%) |
| Native .text bytes | 9,760,768 | 10,334,208 |
| Canonical Wasm type definitions | 1,020 | 1,022 |
| Warm page instructions | 154,503,897 | 154,689,589 (+0.1202%) |
| Page faults | 5,094 | 5,092 |
| Major faults | 0 | 0 |
| Sampled peak RssAnon KiB | 18,412 | 18,428 |
| Live guest heap after empty CLI script + GC, bytes | 379,232 | 376,568 |

The instruction increase meets the 0.2% task budget. The runtime Wasm artifact
meets the normal 2% size bound; the full Zoo/perf merge gate was not run in this
lane. Native text increases by 573,440 bytes (5.875%). Two added canonical
function signatures and no new struct/array types cover the entire task.
The latest group adds zero types. RSS/fault differences are small and noisy;
no resident-memory saving is claimed. The empty-heap difference also reflects
layout/sharing changes and does not imply that adding APIs reduces heap cost.

The final original regressions pass in native, tiered threshold 2 and interpreter
threshold infinity: 15 group/mode runs. The WPT selection reports **863 passes,
zero failures and zero pending tests across 53 distinct files**, including two
JSON-fixture setup cases. Raw rows are docs/web-fetch/final-wpt.json. The two
abort-general selections cover 45 different tests in the same file; their skip
counts overlap and must not be added. Sixteen cases in that file remain excluded
(connection-state/server/browser cases plus the repeated-read discrepancy), four
local-scheme/body cases are excluded (two require a server/browser base, one an
HTTP UTF-16 fixture and one the Blob MIME discrepancy), and three earlier Body
cases are excluded (two server/base cases and empty FormData). This is selected
browser-free WPT coverage, not a claim that the complete directories pass.

Unit-local primitive caches trade some repeated literal boxes/string wrappers
across separately loaded units for fewer runtime exports and host imports.
Primitive value semantics and the hot global-read path are preserved. The page
and empty-script measurements include this tradeoff; a large many-unit program
can retain more duplicate primitive representations, which has not been separately
profiled here. Function/type/field debug names remain available by default and
all names remain available in the explicit all-names diagnostic configuration.

The first final library run found that disabling structuredClone left Fetch's
private clone kernel retained. Fetch now explicitly depends on web_clone: setting
it false removes Request/Response/fetch, in addition to the existing Headers and
FormData dependency rules. This preserves complete removal when no other group
(such as messaging) requires the clone kernel. The default runtime image is
unchanged. The dependency regression and full library repeat cover this fix.

The final allocation review also removed the cleared fetch-cell reference from
consumed bodies and from bodies after their stream takes over lifetime tracking.
Aborted unread bodies retain their rejection reason until first consumption;
finished streams do not reattach a cleanup closure. Keeping 1,000 consumed
64-byte responses alive now measures **996,912 live guest bytes**, versus
**1,132,912** before: **136,000 fewer bytes**, or 136 per response in this workload.
The driver is benchmarks/web-fetch/retained-responses.js and raw values are in
retained-memory.json. Payload bytes were already released before this cleanup;
this saving is completed bookkeeping, not fewer copied payload bytes. It is not
a resident-memory claim. The final modes/WPT and full regression repeats cover
the cleanup, including abort, clone, stream errors and intrinsic tampering.

### Handoff checks

All final checks ran sequentially in foreground systemd scopes with MemoryMax=24G,
MemorySwapMax=0, explicit timeouts and per-command logs under
`target/web-fetch/bookkeeping-final/`:

| Check | Result |
| --- | --- |
| scripts/agent-cargo.sh test --test js_regressions | 1,588 passed, zero failed; default and unoptimized |
| scripts/agent-cargo.sh test --lib | 540 passed, zero failed, 26 ignored |
| scripts/agent-cargo.sh test --test cli | 22 passed, zero failed |
| python3 scripts/agents.py check --path . | exit 0 |

Raw commands, durations and statuses are in final-checks.json. The initial final
library attempt's clone-disabled dependency failure was fixed and the complete
library run repeated successfully; the final bookkeeping change then received
another complete JavaScript/library/CLI/branch-check pass. No Test262 selection
or perf-gate/Zoo campaign was run. No branch was pushed. The final empty-script
heap census repeats the same exact CLI runtime/unit procedure as the earlier
checkpoints. Header/FormData iterable conversion still performs required
observable iterator operations and allocates result/cursor wrappers; guarded
array conversion could be profiled later, without bypassing user getters or
iterator mutation. The exposed unread-tee ownership issue remains as described
above; no resident-memory claim is inferred from guest allocation reductions.
