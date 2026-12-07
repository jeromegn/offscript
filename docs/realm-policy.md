# Realm compilation policy

A Store contains one agent and any number of realms. Browser documents can
share its heap without sharing their string-compilation permission.

## Policy model

`$bp_eval_allowed` is browser-only realm state. `page_set_eval_allowed(i32)`
sets the currently entered realm. Its value follows the existing realm bank
save/load, including JavaScript-only calls, exceptions and nested re-entry.
There is no host round trip on a switch. Non-browser runtimes do not acquire
a browser scalar or a browser policy check.

The first realm starts allowed, as before. A newly created realm inherits its
creator's current value at creation; subsequent changes in either realm are
independent. Realm reset deliberately leaves this one global alone. Creation
runs engine installation and trusted preludes, restores the creator and returns
the new global object. The embedder must enter the child's realm through one
of its functions (`func/fs_realm_enter_probe`), set its document's gate, install
its trusted document bindings, and only then execute author code. Restore with
`func/fs_realm_restore` even if document initialization fails. Bowser's existing
explicit installation of each child's native browser bridge remains necessary.

The governing realm is the current execution context's realm, not the caller's
realm or the realm of `new.target`'s prototype. See ECMA-262
[PerformEval](https://tc39.es/ecma262/2025/multipage/global-object.html#sec-performeval),
[CreateDynamicFunction](https://tc39.es/ecma262/2025/multipage/fundamental-objects.html#sec-createdynamicfunction)
and [GeneratorResume](https://tc39.es/ecma262/2025/multipage/control-abstraction-objects.html#sec-generatorresume).

| Call form | Realm governing PerformEval / CreateDynamicFunction |
| --- | --- |
| Direct syntactic eval | The running function's realm, provided its binding is that realm's intrinsic eval; a foreign eval binding takes an ordinary indirect call. |
| Indirect eval, including `other.eval(source)` | The called eval function's realm. |
| Function, GeneratorFunction, AsyncFunction, AsyncGeneratorFunction | The constructor actually called. A foreign `new.target` affects prototype fallback, not compilation permission. |
| Ordinary direct, method, `call`, `apply`, bound function | The ultimate ordinary/builtin callee's realm. Bound forwarding has no execution context of its own. |
| Callable proxy without a trap | The target's realm on target invocation. Proxy forwarding itself uses the caller's context. |
| Callable proxy with a trap | The trap function's realm while the trap runs; any target it calls enters its own realm. |
| Getter or setter | The accessor function's realm. |
| Callback invoked by a builtin | The callback's realm, restoring the builtin's realm afterwards. |
| Promise reaction, thenable job, queued microtask | The handler/then function/callback's realm during its invocation. |
| Generator next/return/throw from another realm | The suspended generator body's realm during its continuation; the next/return/throw builtin has its own realm before/after that invocation. |
| Async function or async generator after suspension | The saved continuation's realm. The queue and await handoff registers belong to the agent. |

The private Realm record contains its tag, a typed RealmValues bank, and the
opaque host key. Creation saves every bank field. A switch saves fields that
can change after creation, loads the destination bank, and updates
`$fs_realm`/`$fs_realm_tag`. The bank holds realm intrinsics, global object and
environments, reference globals not classified as agent state, three global
environment scalars, and the optional Browser gate. Agent registers and shared
services stay outside it; [realms.md](realms.md) describes the general bank.

`fs_call_explicit` and its generated scalar counterpart compare the function's
realm tag, then `fs_call_in_function_realm` enters the callee, calls it and
restores the prior realm on both exception tags and normal return.
An uncatchable Wasmtime trap (fuel or epoch exhaustion, a host import that
fails, stack exhaustion) unwinds past those handlers. Script unit entries from
`link_script_unit`/`link_lazy_script_unit` and `embedding::import_module` /
`settled_module_entries` therefore record the running realm (two global reads)
and, only when the entry fails *and* a different realm is running, re-enter
the caller's realm with `fs_realm_restore` (or, when the first realm had no
record yet, through its `%eval%`). A JS exception never meets that condition,
so its pending exception is left untouched. The restoring call gets its own
fuel and, after an epoch interrupt, its own deadline; both are put back as the
trap left them. Other host entries (`PageEntry`, direct calls to exports) keep
the earlier contract: the host restores its saved realm token after a trap.
A Wasm instance's own trap (`unreachable` in `WebAssembly.Instance` code)
reaches JavaScript as a catchable `WebAssembly.RuntimeError` and is restored
by the guest.
`fs_function_own_realm` finds the private record below the function's root
scope. Detached bound/proxy forwarding functions adopt the running tag and
forward through the ordinary dispatcher. Getters, constructors and callbacks
use that dispatcher too. A foreign `new.target` uses
`fs_realm_intrinsic_for` for prototype fallback without changing the governing
realm of the called constructor.

The interpreter's direct-call shortcut checks the realm bits before entering
a cached body (`src/tier0/runtime.rs`). Native scalar, feedback and constructor
guards in `src/call_protocol.rs` also check the live function's realm bits.
A foreign target misses the guard and takes ordinary dispatch. The merged
WebAssembly typed-import adapters also remain behind a live code/realm/PLAIN
guard (`src/wasm_import_entries.rs`, `src/web_assembly.rs`). On every import invocation, `fs_web_asm_callback_code` compares the live tag; a mismatch returns -1 and invalidates the cached typed target before ordinary dispatch. Eval-observing callbacks also fail the PLAIN guard and use ordinary dispatch. The ordinary callback dispatcher is tested in both policy directions; the additional Browser Wasm-import probe is blocked by the baseline issue documented below. Same-function
self calls keep the same realm. No inliner or cache may bypass that guard.

## Embedding API

`embedding::RealmId = u64` is an opaque embedder-selected policy key. It is
not required to be unique. The default first-realm key is zero; script-created
realms inherit their creator's key. Assign separate keys to documents that
need different host answers. The whole `u64` range is preserved as i64 bits.

The key is a private field of the Wasm GC `$Realm` record, not a JS property,
name binding or linear-memory address. Before the first record is materialized,
a private Wasm global holds the first realm's key. JavaScript and author
WebAssembly modules have no capability to read or write either location. Author GC types use a separate canonicalization domain, and JS values internalized by author modules become opaque traced host references outside eqref (`docs/web-assembly.md`). A structurally identical author struct therefore cannot satisfy a runtime Realm cast or expose its private host key.
There is no ID map retaining dead realms and no extra ID copying on switches.

Trait signature changes (default answers remain `true`):

```rust
// Before
fn allow_dynamic(&self, kind: units::DynamicKind) -> bool;
fn allow_web_assembly(&self) -> bool;
// After
fn allow_dynamic(&self, realm: embedding::RealmId, kind: units::DynamicKind) -> bool;
fn allow_web_assembly(&self, realm: embedding::RealmId) -> bool;
```

Embedders ignoring realms add an unused parameter to existing overrides.
New convenience functions, all returning `anyhow::Result`. The returned child
global is a Wasmtime `Rooted` value: create/use it inside the embedder’s
`RootScope`, or convert to a deliberately managed root for document lifetime;
release that root when the document is retired:

```rust
pub type RealmId = u64;
pub fn set_realm_id<T: Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
    runtime: wasmtime::Instance, id: RealmId,
) -> anyhow::Result<()>;
pub fn current_realm_id<T: Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
    runtime: wasmtime::Instance,
) -> anyhow::Result<RealmId>;
pub fn create_realm<T: Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
    runtime: wasmtime::Instance, id: RealmId,
) -> anyhow::Result<Option<wasmtime::Rooted<wasmtime::AnyRef>>>;
```

Host Wasm exports are also available:

```text
func/fs_realm_set_host_id        (i64) -> ()
func/fs_realm_host_id            () -> i64
func/fs_realm_create_with_host_id (i64) -> anyref   # new global object
func/fs_realm_create             () -> anyref      # unchanged; inherits key
page_set_eval_allowed            (i32) -> ()       # unchanged; now per realm
```

Set the first key before startup/author code. Explicit creation installs the
supplied key before trusted preludes run. Reading the key for a permission hook
uses the shared runtime's current record directly, including when a lazily
loaded native WebAssembly kernel calls the host from an extension instance.

A browser gate denial remains EvalError. A host `allow_dynamic` denial retains
the existing unsupported-compilation error behavior (TypeError). WebAssembly
compilation denials remain CompileError. `WebAssembly.validate` does not compile
and does not call the compilation permission hook. Synchronous Module and
asynchronous compile check permission before native compilation/cache lookup.

## Audit

The classifications below describe the resulting implementation. Configuration
chosen when a runtime is built is immutable code configuration, not a document's
CSP; it is necessarily shared by documents using that runtime.

| State / capability | Classification and result |
| --- | --- |
| Browser `$bp_eval_allowed`, `page_set_eval_allowed` | **Per realm; fixed.** Optional browser scalar, saved only when present. Reset inherits it. No other `page_set_*` policy setter exists in `src/browser/`. |
| `$bp_tt_eval`, `$bp_tt_function`, `$bp_tt_dynamic_function` | **Per realm.** Trusted adapter callbacks, native compiler closure and each realm's intrinsic eval are intentionally separate. |
| `$bp_tt_brand` | **Agent-wide by design; fixed.** One private brand per Store, initialized only once. Trusted values follow objects across realms. Recognizing a foreign trusted value does not grant permission to compile: the receiving callee's gate and adapter still run. |
| `$bp_tt_buffer`, `$bp_tt_capacity` | **Agent-wide by design.** Grow-on-demand synchronous staging scratch, no policy or persistent source identity. Existing MAX_TEXT quota and host memory cap apply. |
| `$br_memory`, `$bp_inbound`, capacities, `page_alloc/free`, bridge codecs | **Agent-wide by design.** Request/reply and transfer scratch. Embedders must finish consuming a synchronous request before reusing its slot. Not a document policy container. |
| Other `page_*` exports | Execute/dispatch/drain in the currently entered realm; host must enter the intended document. Heap statistics and Store budgets measure the agent. No hidden per-document setting. |
| Host string and Wasm permissions | **Per realm answers; fixed.** Hook arguments identify the executing realm. Hook implementations and host state remain embedder-owned. |
| Optional web groups / browser rules / binding sources | **Agent-wide by design.** Immutable runtime compiler configuration. Browser bindings are configured once per compiler process and run as trusted per-realm installation. |
| Dynamic linked-code cache, literal and expression fast paths, disk/native caches | **Agent-wide by design.** Source/kind/flags/compiler/runtime identity keys store code, not permission. Browser checks precede compilation; `allow_dynamic(realm,kind)` runs before source reading, literal shortcuts and all host cache hits. Executed entries receive the current environments and create functions with the current realm tag. |
| Per-site eval caches | No separate cache of permission decisions. Native and interpreter eval sites enter `fs_direct_eval`/`fs_eval_builtin` on every use. Bytecode/property/target caches cannot bypass their gate; realm guards precede direct dispatch. |
| Module JS maps and environments | **Per realm.** Each prelude instance owns its module records, namespaces, evaluation and imports. Source/native compilation artifacts may be shared. |
| Host module-loaded set and `import.meta.url` map | **Agent-wide and wrong; fixed.** Now partitioned by internal realm tag, not the possibly repeated host policy key. A module registered in A cannot suppress registration in B or replace A's URL. Lookups borrow keys; no per-hit String clone is added. |
| Module compilation cache | **Agent-wide by design.** Source/compiler keyed reusable native artifacts. ModuleLoad/Module host permission check precedes lookup/reuse. A private module record already loaded in that realm remains a loaded record when permissions change; policy is not retroactive code revocation. |
| Lazy WebAssembly intrinsic namespace | **Per realm; fixed upstream and integrated.** `origin/main` at `90d16e2b` adds the realm bank and shared cross-realm brands/caches. This branch merged that mainline commit, preserving the per-realm policy and host identity hooks. Both materialization orders have strict intrinsic-realm assertions. |
| WebAssembly native module cache | **Agent-wide by design.** Byte/engine keyed compiled modules; permission is checked on every synchronous/asynchronous compilation request, including hits. Existing Module objects may be instantiated after a policy change. |
| `$fs_jobs` and ring indices | **Agent-wide by design; fixed.** The array was per realm but head/count/mask were shared, causing out-of-bounds access on cross-realm job enqueue. Slots are cleared on dequeue; after a full drain at most 256 five-reference slots (5 KiB plus the array header) remain. Larger backing arrays are dropped. Pending work is still subject to Store heap/microtask budgets. |
| `$fs_async_resume_value` and resume status | **Agent-wide by design; fixed.** An execution handoff written before a continuation switches realms, cleared after use. Not intrinsic or document state. |
| JAWSM fetch handler | Agent-wide by default. Any realm with JAWSM access can replace the shared handler. Selecting `JavascriptOptions.host_fetch` omits the setter in every realm. |
| Rust fetch transport | One Host per Store. Network starts and local URL policy receive the called fetch function’s realm ID. Relative URL parsing uses the called function’s current document base. Body constructors consult their realm’s snapshot cap. Upload buffering and the decision to stream use the fetching realm. Foreign blob URL reads require the Host’s permission for the fetching and owning IDs. Later events use the ID saved at dispatch. See [Host fetch](host-fetch.md). |
| JAWSM event clock/report hooks | **Agent-wide by design; made explicit.** Shared with the existing agent clock counters. EventTarget instances/listeners/global event targets remain realm/object state. Any exposed realm can replace the hooks. |
| JAWSM performance clock and origin | **Agent-wide by design; made explicit.** Intrinsic Performance objects remain per realm. Any exposed realm can read effects or replace clock configuration. |
| JAWSM user agent | **Agent-wide by design; made explicit.** Navigator objects remain per realm; the configured product string is shared. Any exposed realm can replace it. |
| JAWSM timer scheduler and timer registry | **Agent-wide by design; made explicit.** Scheduler, ID allocation and cancellation agree. Timers keep callbacks' realms through ordinary invocation. A realm with JAWSM/timer access can replace scheduling or cancel a known agent timer ID. String timer handlers remain disabled. |
| Template site objects | **Per realm; fixed.** A GC map owned by the Realm Record supplies cooked/raw objects to native code, interpreter sites and promotions. First-realm native cache roots are cleared before another realm exists; later native and recipe paths use the owning map. See [realm-templates.md](realm-templates.md) for lifetime, specialization, tests and measurements. |
| RegExp literal site records | **Agent-wide by design.** Cached pattern records have immutable source/flags and lazily materialized internal matcher metadata; each evaluation creates a fresh RegExp using the executing realm's prototype. No mutable lastIndex is shared. |
| Script-source text registry | **Process-wide by design.** Bounded at 64 MiB (including expected UTF-16 copies and line tables); dynamic artifacts hold transient registrations. Churn in one realm can evict another realm's `Function.prototype.toString` text, which then reports a native-function form. Browser hosts may implement `script_source` with their own retained document source instead. No permission decisions are cached here. |
| Stack-trace script URL names | **Process-wide and wrong for document attribution; remains.** `script_sources::set_name` keys its bounded (4,096-name) process registry by source-text identity, and overwrites a previous URL for identical text. Another document loading that text under another URL can change later stack labels. Compilation admission still passes the realm gate. Correct attribution needs a module/link-context frame identity, including same-text modules under different URLs in one realm; changing only the realm-policy cache key would not fix it. |
| Call-depth, microtask, memory and interruption budgets | **Agent-wide by design.** Store resource controls, not document CSP. Public host exports affect the whole agent. |

JAWSM integration setters are capabilities, not a CSP boundary. A browser
embedder should capture them in trusted installation and keep them away from
author code when documents must not reconfigure shared services. Their previous
reference/numeric classification split was inconsistent; this change does not
add a document membrane.

Remaining costs and limits: module key/URL bookkeeping lives for the Store's
lifetime, as before; partitioning does not introduce GC roots to realms, but
metadata for retired realms is not pruned. Evicting a still-live realm's loaded-key set would duplicate module records, so a simple LRU cap would be incorrect. Shared service hooks retain at most their currently configured callbacks (and those callbacks’ realms), until replaced. A weak realm-lifecycle notification
would be needed to reclaim it safely. Stack URL attribution likewise needs
module/link-context identities rather than the existing source-only registry;
the overwriting behavior above is direct source evidence for that follow-up. The scratch staging buffers keep their
high-water capacity, subject to existing quotas. Template-object sharing has since been repaired; see [realm-templates.md](realm-templates.md). Load-module and
other service hooks retain their existing signatures; the permission hooks
supply the new identity, and a host doing reentrant document service work must
keep the corresponding document context correctly scoped.

## Validation and cost

The Rust tests in `src/realms.rs` use a Browser runtime with inert DOM imports,
trusted script loading and actual eval/Function constructors. They cover both
policy directions, nested and exceptional returns, bound functions/proxies/
accessors/callbacks, foreign new.target, suspended generators and async bodies,
promise and thenable jobs, inherited permissions, full-width IDs, host cache
hit denials, synchronous/asynchronous Wasm compilation, cross-realm Trusted
Types brands, and module maps with repeated host policy keys.

The ignored `realm_policy_switch_instruction_probe` runs 200,000 calls to
another realm's Object.getPrototypeOf. `REALM_POLICY_BENCH_N=0` is the equivalent
setup-only control. Measure each with `perf stat -e instructions:u`, pin to one
CPU, warm/discard compilation, subtract the paired zero count and divide by
200,000. The baseline CLI and library probe binary were preserved before
runtime edits at `target/realm-policy/baseline-62529cf5` and `baseline-lib`.
Only the test fixture was added to the latter; its runtime is 62529cf5.

Existing cache bounds remain: the data-only eval expression cache stops at
128 entries or 1 MiB (individual source limit 4 KiB), then falls back to native
compilation. The process module reuse list holds at most 256 units or 64 MiB
of data plus Wasm. That byte weight excludes the retained Wasmtime modules'
native text, so it is not an RSS cap; a future memory-budget change should
include native text rather than interpreting the current counter as total
resident memory. Store module bookkeeping has the lifetime limitation above.
The measured private dynamic global-handle array grows from 21 slots / 504 bytes
to 24 / 576 bytes (+72), allocated on first use. The native Wasm service's
optional pair of cached Global handles is 48 bytes, allocated with that service.
Neither cache stores GC realm values or creates a per-realm host allocation.

Actual default-Browser layout accounting on this x86-64 build uses the
vendored copying collector's 12-byte header, eight-byte object alignment and
four-byte GC references. This comparison includes the merged upstream Wasm
bank changes:

| Layout | 62529cf5 | Candidate |
| --- | ---: | ---: |
| RealmValues reference fields | 645 | 639 |
| RealmValues i32 fields | 3 | 4 |
| RealmValues bytes | 2,608 | 2,584 |
| Realm record bytes | 24 | 32 |
| Combined bytes per materialized realm | 2,632 | 2,616 |

The combined reduction is 16 bytes per materialized realm, before payload
objects. The exact bank depends on enabled web groups: six of this policy
change's eleven newly shared reference globals are present in the default
Browser configuration; the other five belong to optional services. The first
key global adds eight bytes per runtime; no Function object grows. This is
layout accounting, not a claim about RSS. Identity queries use a temporary
RootScope so between-turn queries cannot accumulate roots to inspected realms.
The identity field is read only on permission/host queries; ordinary calls and
switches have no ID work.

The module-isolation test exercises the host flag-8 URL query directly. An
exploratory Browser module body using `import.meta.url` failed with TypeError
before any second realm existed; that separate frontend issue is not fixed or
attributed to the baseline here. Module registration isolation and per-realm
URL lookup are covered independently.

### Final checks

All builds used `scripts/agent-cargo.sh` with its normal 4 GiB build limit; no
memory-limit retry was needed. Checks ran sequentially in foreground scopes
with `MemoryMax=24G`, `MemorySwapMax=0` and explicit timeouts. The Cargo profile
is named `test262`; no Test262 suite or runner was invoked. `origin/main` at
90d16e2b was merged and the checks below rerun; a final fetch found it unchanged.

| Check | Result |
| --- | --- |
| Browser policy selection, native | 7 passed (also passed in the full library run after stronger inline-eval assertions). |
| Browser policy selection, threshold 2 | 7 passed; deterministic tier-up, interpreter use and native promotions asserted. |
| Browser policy selection, threshold inf | 7 passed; interpreter use and zero native promotions asserted. |
| `--test js_regressions`, default + unoptimized | 1,730 passed, 0 failed, from 865 scripts. |
| `--lib` | 585 passed, 30 ignored, 0 failed. |
| `--test cli` | 27 passed, 0 failed. |
| Corpus, threshold 2, CHECK_ENCODE=1, timeout 3000 | 1,730 cases; 131,267 interpreter entries; 9,138 compilations; 0 failures. |
| Corpus, threshold inf, CHECK_ENCODE=1, timeout 3000 | 1,730 cases; 26,689,937 interpreter entries; 0 compilations; 0 failures. |
| `scripts/agents.py check --path .` | Passed. |
| Candidate CLI build | Passed. |
| Performance gate | Passed with stricter 5% score / 15% compile / 2% size budgets. |
| Additional ignored Browser JSON reproducer | Fails as expected; baseline control passes and baseline JSON case fails. See limitation below. |

Exact commands, environments, exit codes and timings are retained in
[realm-policy-checks.json](realm-policy-checks.json). Permission tests cover
small cached strings in both realms; the existing corpus and Zoo gate cover
larger programs and allocations. Library/JS checks use the wrapper's four
workers; instruction measurements are pinned to CPU 2, and the gate to 2,3.

### Instruction measurements

After warming/discarding compilation, three interleaved baseline/candidate
pairs subtract their own zero-iteration setup. Values are median user-space
instructions per loop iteration; each cross-realm iteration enters and leaves
the foreign builtin's realm.

| Probe | Iterations per sample | 62529cf5 | Candidate | Change |
| --- | ---: | ---: | ---: | ---: |
| Foreign Object.getPrototypeOf | 200,000 | 10,343.49 | 10,265.52 | -0.754% |
| Same-realm control | 200,000 | 1,549.08 | 1,549.47 | +0.0251% |
| Longer same-realm control | 2,000,000 | 1,545.42 | 1,545.46 | +0.00236% |

The longer control was repeated to reduce setup-subtraction noise. Its much
smaller relative difference supports unchanged ordinary call work; it is not
a claim of a same-realm speedup. There is no measured switch regression.
These measurements include the merged upstream Wasm work, not only this
policy patch. Raw paired counts and binary hashes are in
[realm-policy-switch.json](realm-policy-switch.json).

### Repository gate metrics

The saved baseline CLI SHA-256 is
`bd3324879658b9a0e9ebff5e1448ec4cf348f0c878852d0937f4495b13ff0fc1`;
the candidate is
`3bb6480f5407d74b22bab9c9796eac7f67e2e132e8a531537a54a681ff1f6877`.
Both use the agent wrapper's same optimized Cargo profile. The gate used
five score repetitions, three compiles and two instruction repetitions,
alternating executables. Scores are higher-is-better. Compilation CPU time,
page faults and peak RSS are separate from warmed execution instructions;
run peak RSS is reported, not used as a regression gate.

Every comparison metric follows below; [realm-policy-gate.json](realm-policy-gate.json)
also retains every raw sample, median and cold native-compilation instruction
count. Each emitted Wasm module grows by 179 fixed bytes in this merged
comparison (maximum 0.0173%); warmed Zoo instructions vary by at most 0.0013%.
String append uses 89,192,825.5 instructions for n=250,000 and 356,032,588 for
4n, scaling 3.99172 versus the 4.5 limit.

| Metric | Baseline | Candidate | Change |
| --- | ---: | ---: | ---: |
| string-append.scaling | 4 | 3.991718 | -0.2071% |
| minimal.compile_seconds | 0.297417 | 0.294045 | -1.1338% |
| minimal.compile_instructions | 3,049,302,667 | 3,049,836,082 | +0.0175% |
| minimal.wasm_bytes | 1,040,632 | 1,040,811 | +0.0172% |
| minimal.compile_page_faults | 21,634 | 21,591 | -0.1988% |
| minimal.compile_peak_rss_kib | 128,856 | 128,128 | -0.5650% |
| raytrace.instructions | 882,696,439.5 | 882,687,734.5 | -0.0010% |
| raytrace.score | 6,714 | 6,747 | +0.4915% |
| raytrace.compile_seconds | 0.372967 | 0.370468 | -0.6700% |
| raytrace.compile_instructions | 3,939,449,547 | 3,940,473,313 | +0.0260% |
| raytrace.wasm_bytes | 1,586,895 | 1,587,074 | +0.0113% |
| raytrace.compile_page_faults | 20,471 | 20,281 | -0.9281% |
| raytrace.compile_peak_rss_kib | 121,876 | 121,248 | -0.5153% |
| raytrace.run_peak_rss_kib | 33,056 | 32,268 | -2.3838% |
| richards.instructions | 677,164,556 | 677,169,145 | +0.0007% |
| richards.score | 3,410 | 3,385 | -0.7331% |
| richards.compile_seconds | 0.354122 | 0.356234 | +0.5964% |
| richards.compile_instructions | 3,760,274,509 | 3,760,489,216 | +0.0057% |
| richards.wasm_bytes | 1,550,691 | 1,550,870 | +0.0115% |
| richards.compile_page_faults | 19,254 | 19,171 | -0.4311% |
| richards.compile_peak_rss_kib | 119,124 | 117,452 | -1.4036% |
| richards.run_peak_rss_kib | 30,716 | 30,384 | -1.0809% |
| navier-stokes.instructions | 1,640,586,234 | 1,640,565,797 | -0.0012% |
| navier-stokes.score | 7,318 | 7,332 | +0.1913% |
| navier-stokes.compile_seconds | 0.359302 | 0.35489 | -1.2279% |
| navier-stokes.compile_instructions | 3,799,179,775 | 3,799,429,370 | +0.0066% |
| navier-stokes.wasm_bytes | 1,551,339 | 1,551,518 | +0.0115% |
| navier-stokes.compile_page_faults | 19,340 | 19,253 | -0.4498% |
| navier-stokes.compile_peak_rss_kib | 118,996 | 117,892 | -0.9278% |
| navier-stokes.run_peak_rss_kib | 31,364 | 30,784 | -1.8493% |
| deltablue.instructions | 859,105,738 | 859,115,793.5 | +0.0012% |
| deltablue.score | 3,398 | 3,385 | -0.3826% |
| deltablue.compile_seconds | 0.368054 | 0.366081 | -0.5361% |
| deltablue.compile_instructions | 3,871,724,622 | 3,872,206,568 | +0.0124% |
| deltablue.wasm_bytes | 1,573,274 | 1,573,453 | +0.0114% |
| deltablue.compile_page_faults | 20,248 | 20,164 | -0.4149% |
| deltablue.compile_peak_rss_kib | 123,240 | 122,120 | -0.9088% |
| deltablue.run_peak_rss_kib | 34,688 | 34,100 | -1.6951% |
| splay.instructions | 661,643,799 | 661,636,783 | -0.0011% |
| splay.score | 5,607 | 5,697 | +1.6051% |
| splay.compile_seconds | 0.34518 | 0.339291 | -1.7061% |
| splay.compile_instructions | 3,569,928,657 | 3,570,395,003 | +0.0131% |
| splay.wasm_bytes | 1,112,577 | 1,112,756 | +0.0161% |
| splay.compile_page_faults | 18,710 | 18,733 | +0.1229% |
| splay.compile_peak_rss_kib | 118,092 | 117,072 | -0.8637% |
| splay.run_peak_rss_kib | 270,420 | 270,044 | -0.1390% |
| crypto.instructions | 848,327,302.5 | 848,317,670 | -0.0011% |
| crypto.score | 3,790 | 3,781 | -0.2375% |
| crypto.compile_seconds | 0.412759 | 0.416573 | +0.9240% |
| crypto.compile_instructions | 4,384,372,044 | 4,385,269,009 | +0.0205% |
| crypto.wasm_bytes | 1,684,801 | 1,684,980 | +0.0106% |
| crypto.compile_page_faults | 22,104 | 22,135 | +0.1402% |
| crypto.compile_peak_rss_kib | 129,604 | 129,272 | -0.2562% |
| crypto.run_peak_rss_kib | 32,032 | 31,376 | -2.0480% |

### Existing Browser JSON metadata limitation

An additional Wasm-import callback probe exposed a baseline Browser issue:
`JSON.parse('{"module":"m","name":"f","kind":"function"}').module`
is `undefined`, although JSON serialization retains all fields. This also
prevents constructing an importing Wasm instance (the guest reads those JSON
metadata fields). The saved `62529cf5` runtime reproduces it, while the same
fixture's control passes; Node returns the expected `m` and the valid Wasm
module returns 42. `browser_json_member_lookup_for_wasm_metadata` is an ignored
reproducer in the existing realm test module. It is not a policy bypass.
The earlier Browser `import.meta.url` probe failed similarly; the policy
regression therefore tests the underlying host URL map directly. The merged
upstream ordinary-runtime Wasm import/realm regressions remain enabled.

## Stack URL attribution: remaining follow-up

This is still unfixed. `script_sources::set_name` is a process-wide map from
`(FNV-1a hash of UTF-16 source, UTF-16 length)` to a single display name.
`dynamic::module_unit` calls it with the host's canonical module key after
linking, including reuse from compiled caches. Other registration paths also
name text this way. It is not keyed by Store, Realm, module record or link.
A new registration overwrites the previous name for identical text. At 4,096
distinct named sources the registry can clear all names, affecting other
documents' subsequent lookup too.

For example, document A loads source S as `/victim/library.js`. An
attacker-controlled document B in the same engine process serves exactly S
under `/attacker/copy.js` and loads it. Later, an unformatted frame of A's
copy can display `/attacker/copy.js:line:column` in Error.stack. Public/common
bundle text suffices; no hash collision or access to A's private variables is
needed. B can choose names only insofar as the embedding loader accepts those
canonical module keys or source display names. This changes attribution, not
which code executes, its line/column offsets, its realm, or compilation
permission. Stack URLs must not be treated as a policy principal. The scope is
the shared process registry, including separate Stores in that process.

Timing matters: `stack_traces::Entry::format` consults that map, while
`Entry::line` and the per-callsite line cache retain formatted UTF-16 lines.
Already formatted lines can retain their earlier name; not-yet-formatted
frames/callsites can pick up B's name. Transient eval/Function frames format
while captured, whereas ordinary source frames can be formatted later. A
wrong name, once cached, need not revert when the registry is overwritten
again. `Frames::by_function` deduplicates by source hash, length and function start;
`pcs` maps code addresses to those entries, and `site_lines` keys on entry/site.
Those keys also omit the link context and can conflate linked instances.

A repair needs an immutable **link-context identity**, separate from source
text identity. Each script/module instantiation would bind its accepted
origin/display name to that context, and frame capture/format caches would key
on context plus source/site. A RealmId alone is insufficient: one realm can
load identical text at two URLs. Reusable native artifacts should remain
context-independent; binding supplies the context. Stack capture must recover
the executing Wasm instance/link context even when instances share code PCs
(for example through frame/instance metadata or private generated context
metadata). This requires auditing `stack_traces::Frames`' function/PC/site keys and
persisted/native-cache metadata, not merely changing `set_name`'s HashMap key.
Captured stack handles should retain the required immutable name snapshot
without retaining a dead document; context registrations need an explicit
artifact/Store lifecycle and cache invalidation. No stack-URL code is changed
by the template repair.
