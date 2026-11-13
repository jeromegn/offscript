# Pure computation web built-ins

This work starts at `0b99f196`. APIs are added in order and costed before
starting the next. DOMException, base64, events, abort and structuredClone are
implemented. Round 2 removes a native metadata loading cost before adding
structuredClone. Headers remains out of scope. No Test262 campaign is run.

## DOMException

Implemented in the shared Wasm runtime, with no host API or startup compilation.
`new DOMException(message = "", name = "Error")`, branded enumerable getters,
all 25 constants on constructor/prototype, the legacy name-to-code table,
Error.prototype inheritance, subclassing, `instanceof`, and
`Symbol.toStringTag` follow [Web IDL](https://webidl.spec.whatwg.org/#idl-DOMException).
Obsolete names DOMStringSizeError, NoDataAllowedError and ValidationError have
constants but return code 0. Unknown names also return 0.

Instances use the existing ErrorData and stack capture/formatting path (see
[error-stack.md](error-stack.md)), including the engine's inherited lazy stack
accessor, stackTraceLimit and captureStackTrace. Node instead has an own stack
property. Stack frame formatting has the same documented differences as Error.
Names/messages live in an engine-private weak collection: an exception's data
is reachable only from that exception, never retained by a global instance map.

The constructor and prototypes materialize on the first global read or internal
exception creation. The global initially has a configurable lazy accessor;
reading it replaces it with a writable/configurable, non-enumerable data
property. Assigning or defining an embedder replacement does not create the
intrinsic prototype. Deleting the global does not affect internal exceptions.

`JavascriptOptions.web_exceptions` defaults to true. Script and Browser include
it; Test262 forces it off, as with text_codecs. Closed native-only output omits
it. The option participates in the shared option bits used by runtime, unit,
lazy-program and precompiled-runtime cache keys. Rebuild precompiled runtimes.
The CLI uses defaults. Embedders can set the option false or assign/define their
own global in their initialization script.

These built-in functions, constructors, getters, setters and methods stringify as native code through the engine's existing Function.prototype.toString path, as TextEncoder and TextDecoder already do.

## Cost model and measurement

Absent use, only the lazy global descriptor and its getter/setter functions are
allocated. There is no prototype, constants table of boxed values, brand table,
instance list or timer. Runtime names reside in immutable linear segments. On use, each exception allocates its independent
stack and private name/message/code record. No input or exception is retained
by the constructor.

Measurements use an executable rebuilt from the exact `0b99f196` sources,
the test262 Cargo profile, CPU 16, tiered mode with the default threshold, and
`/data/ferro-agents/shared-bench/page.js`. Warm process instructions include
startup, cache loading, page execution and shutdown. Page faults are perf
counters; peak RssAnon is sampled from /proc every 2 ms (0.2 ms in the final
round-2 measurements), a lower bound rather than exact high-water accounting. Live heap is after a forced guest GC following
an empty Script unit. Compilation memory is excluded from runtime memory.
`benchmarks/web-builtins/presence.py` preserves every raw sample and artifact
size. Counters are medians of seven alternating visits; shared-host elapsed
time is not treated as a performance result.

| Complete item | Runtime Wasm bytes | Native text bytes | Page instructions | Page faults | Peak RssAnon KiB | Live startup heap bytes |
|---|---:|---:|---:|---:|---:|---:|
| Baseline 0b99f196 | 1,726,955 | 8,368,128 | 155,115,749 | 3,916 | 17,728 | 368,072 |
| + DOMException | 1,739,295 | 8,384,512 | 155,005,682 (-0.071%) | 3,864 | 17,392 | 366,680 |
| + atob/btoa | 1,742,907 | 8,392,704 | 155,108,404 (+0.0017%) | 3,999 | 17,712 | 369,656 |
| + events | 1,785,918 | 8,450,048 | 155,447,389 (+0.224%) | 3,888 | 17,900 | 366,304 |
| + abort | 1,812,101 | 8,491,008 | 155,728,235 (+0.394%) | 3,949 | 18,044 | 369,968 |
| + native metadata index fix | 1,812,101 | 8,491,008 | 153,900,494 (-0.788%) | 3,945 | 17,596 | 369,968 |
| + structuredClone | 1,817,240 | 8,507,392 | 154,008,645 (-0.707%) | 3,922 | 18,368* | 371,608 |
| All five, native reflection | 1,760,297 | 8,507,392 | 153,959,943 (-0.748%) | 3,916 | 18,360* | 368,600 |

Round 1's total budget was +0.3% page instructions and about 150 KiB native
text. Round 2 requires all four groups within +0.1%, then gives clone another
+0.1% and about 60 KiB native text. Both pass. *The final two rows use the improved 0.2 ms RSS sampler; their matched
original baselines are 18,308 and 18,316 KiB respectively. Older 2 ms RSS rows
miss short peaks and must not be subtracted from these rows.*

Node 24.16.0 accepts an object as the second constructor argument as a
Node-specific `{name, cause}` dictionary and does not ToString that object.
This implementation follows the requested string `name` argument, including
observable message-then-name ToString ordering. The regression uses engine-only
assertions for that documented deviation and Node-generated output otherwise.

DOMException adds 12,340 Wasm bytes and 16,384 native text bytes. The measured
live heap change is -1,392 bytes; this includes changes in global property
storage/layout and is not a claim that an additional descriptor is free.
Pre-GC startup allocation is 486,464 versus 485,072 bytes. The raw presence
samples are [dom-exception-presence.json](web-builtins/dom-exception-presence.json).

The first draft exceeded the instruction limit by 8.7%. Profiling and placement
diagnostics isolated an existing boundary problem: independent scripts used
ceil(manifest.data_end / 64 KiB) as their virtual origin even when the encoded
runtime reserved more memory pages. The added metadata crossed that boundary;
the page's 4.6 MB descriptor payload then required pointer relocation and COW
faults on every visit. independent_layout now takes the maximum of data end
and the manifest's existing memory_pages. The general relocation fallback is
unchanged, and a library invariant checks that a unit origin clears reserved
runtime memory. This is why inclusion with the fix reduces the measured page
count slightly; the draft's extra work is not an intrinsic DOMException cost.
Binary offset metadata uses add_raw_data and is omitted in signature-only
unit views (including full-body diagnostic views); only genuine names enter canonical name tables. Private web helpers
are not exported, following the codecs' pattern.

Item 1 validation: dom-exception.js has pinned-Node-generated stdout and passes
native, threshold-2 tiered and interpreter-only runs. The library inclusion
check passes for enabled/disabled Script runtimes and checks Test262 exclusion,
reserved-memory placement, and continued availability of both text codecs.
Later sections record the subsequent completed items.

## HTML base64 globals

`JavascriptOptions.web_base64` defaults on for Script and Browser, off for
Test262. `atob`/`btoa` are ordinary writable/configurable, enumerable
native function globals with length 1. Their name/length metadata stays lazy;
no prototype or closure is needed. No input is retained after return.

Both convert once with ToString, require one argument and reject construction.
`btoa` accepts exactly binary strings (all UTF-16 units at most 255).
`atob` follows HTML's forgiving base64 rules: only ASCII whitespace is ignored,
only the standard alphabet is allowed, correctly placed optional padding is
accepted, and nonzero discarded bits are allowed. Bad inputs throw intrinsic
DOMExceptions named InvalidCharacterError even if the public DOMException
binding is replaced. This follows the
[HTML algorithms](https://html.spec.whatwg.org/multipage/webappapis.html#atob).

The hot work is in Wasm. btoa shares the extracted Uint8Array.toBase64 encoder;
atob calls the existing Uint8Array.fromBase64/setFromBase64 decoder in loose
mode. Immutable Latin-1 input is read directly without a byte copy; wide input
is validated/narrowed in one Wasm pass. atob decodes once into an upper bound
then trims only if padding/whitespace leaves excess capacity. Small outputs
therefore cannot retain a large whitespace input's backing allocation. A
whitespace-heavy input still allocates the temporary upper bound; it is freed
after the call. Kernels have no per-character host calls or string concatenation.

Switching web_exceptions off removes its global but retains private exception
support when another enabled group needs DOMExceptions. Switching web_base64
off removes both globals, its functions and metadata. All option combinations
have separate cache identities. Assign/define either global to replace it.
Node 24.16.0 does not expose the Uint8Array base64 APIs; the regression compares
HTML globals directly with Node and checks shared typed-array kernels only
where those methods are available.

HTML globals are non-constructible Web IDL operations. Node 24 instead exposes
constructible JavaScript functions; the regression checks the standard's
TypeError on Ferroscript and normalizes that documented Node deviation.
Node-specific ERR_MISSING_ARGS error codes are not provided.

### Base64 measurement

Cumulative inclusion after item 2 is **15,952 Wasm bytes and 24,576 native text
bytes**, within both presence budgets. The paired baseline for this batch is
155,105,810 instructions, 4,004 faults, and median sampled peak RssAnon 17,864
KiB. All major-fault counts are zero. Inclusion/exclusion and private exception
support pass the library check. Both item scripts pass all three modes.

Median instructions per input character (three N-minus-zero samples, CPU 16):

| Operation | Input characters | Ferroscript native | Node 24.16.0 |
|---|---:|---:|---:|
| btoa | 16 | 74.036 | 64.389 |
| btoa | 1,024 | 24.654 | 3.826 |
| btoa | 1,048,576 | 24.256 | 1.281 |
| atob | 16 | 95.094 | 76.266 |
| atob | 1,024 | 40.034 | 3.540 |
| atob | 1,048,576 | 39.142 | 1.205 |

The btoa source is Latin-1 ASCII; atob source repeats YWFh, with exactly the
reported input length. Loops run 200,000 / 32,768 / 32 calls respectively;
allocation, GC and checksum work are included. Node counts include its JIT
workload. Node's large-input samples vary more than Ferroscript's, so the raw
samples are retained. Loads were about 3.9–4.2 in the final batch.

The shared decoder's guarded packed-Latin-1 quartet path avoids two generic
string-helper reads per character. Whitespace, padding, invalid units, strict
tails and small destinations continue in the original state machine. This
reduces 1 MiB atob from 132.642 to 39.142 instructions/character (70.5%). The
extra fast path does not increase the page-rounded native text size in this
batch. Regression assertions include strict overflow bits, large buffers,
partial destination writes and late errors. The 1,555-case forgiving-input
matrix and all 256 encoded byte values match Node.

Remaining costs are scalar sextet classification, GC array checks/stores and
allocation/zeroing. btoa also reads the alphabet and writes four individual
bytes for each three input bytes. There is no SIMD base64 kernel. A shared
SIMD/packed-store experiment would need profiling and its own code-size budget;
the current result does not approach Node's large-input throughput.

Raw [presence](web-builtins/base64-presence.json),
[throughput](web-builtins/base64-throughput.json), and
[pre-fast-path counts](web-builtins/base64-throughput-before-fast-path.json)
are preserved. Reproduce with benchmarks/web-builtins/base64.py and presence.py.

## Tree-free DOM events

`EventTarget`, `Event`, and `CustomEvent` use native state records in the Wasm
runtime. Class-shaped APIs could use a compiled JavaScript prelude; this group
uses shared native getter/method bodies plus immutable descriptor metadata to
keep native text and per-instance storage small and keep hot dispatch in the
same tier in every execution mode. No JavaScript is parsed at program startup.

Targets allocate no listener storage until registration. Listeners are ordered
nodes; each dispatch phase remembers the tail that existed at its beginning.
New capture listeners wait for a later dispatch; listeners added during capture
can participate in the later target bubbling invocation. Removed callbacks and
signal references are cleared immediately. Tombstones remain only while a
nested dispatch is active and are swept on return from the outermost dispatch.
No listener-array snapshot is allocated. Dispatch without removals does not
sweep. A capture count skips the capture pass on ordinary bubble-only targets.
There is no global registry of targets, events or listeners. Listener lookup
and removal still scan the ordered list. Each invocation still enters the
shared callback ABI, including argument materialization wherever scalar-call
lowering cannot eliminate it; the allocation claim concerns snapshots, not all
callback execution.

Event supports DOM state/getters, cancellation and propagation methods,
composedPath, returnValue/cancelBubble/srcElement/initEvent and phase constants.
CustomEvent adds detail and initCustomEvent. isTrusted is an own, enumerable,
non-configurable getter as required by LegacyUnforgeable. Public construction
and dispatch produce untrusted events. Target remains after dispatch;
currentTarget, phase, path and propagation flags are cleared. initEvent also
clears target/cancellation/trust, preserves composed, and is ignored during
dispatch after converting its arguments. Once listeners are removed before
calling them. Passive listeners cannot cancel. Listener objects read handleEvent
once per invocation with the listener object as this.

There is no parent-chain extension. Browser embedders replace these classes
with their tree-aware implementation; a small parent hook alone would not
supply retargeting, shadow boundaries or composed-path semantics.
`JavascriptOptions.web_events: Option<bool>` is None by default: enabled for
Script and omitted for Browser. This Browser default is the integrator's
assumption, not a platform requirement. Some(true) opts Browser into the
built-ins; Some(false) removes the group. Test262 always omits it. The option's
three states are distinct in cache and precompiled-runtime identities.
Assign/define the writable/configurable globals to replace the classes.

### Embedder event hooks

Materialize the group, then install hooks in the initialization script:

```javascript
void Event;
JAWSM.webEventHooks({
  now() { return myMonotonicMillisecondsSinceTimeOrigin(); },
  reportException(error) { myUncaughtErrorReporter(error); }
});
```

The functions are snapshotted until webEventHooks is called again. Passing
undefined/null clears the hooks and releases those closure roots. No property
lookup is performed on each event or reported exception. Hooks are not present
until the event group materializes.

Without now, timeStamp is a nondecreasing millisecond clock based on the
existing ferroscript:js now import (CLI: SystemTime since Unix epoch), relative
to the first event's clock read. Backward wall-clock adjustments are clamped.
Thus the default origin is lazy and resolution is 1 ms, rather than Node's
process-relative high-resolution clock. An embedder needing its own time origin
or resolution supplies now. Existing events retain their captured timestamp.
No clock is read when programs never construct an event.

Without reportException, a listener exception uses the existing uncaught-error
reporter: Uncaught plus the string form on fd 2. Dispatch continues. A supplied
reporter runs synchronously; if it throws, its exception is reported by that
same default reporter and dispatch still continues. Only listener invocation
and exception reporting are catch regions; ordinary application execution is
unchanged. This implements DOM's report-the-exception step without an event
loop error task or a browser ErrorEvent.

### Differences from the pinned Node oracle

The implementation follows [DOM](https://dom.spec.whatwg.org/#events) for these
Node 24.16.0 deviations. Node invokes capture/bubble listeners in registration
order, reads listener-object handleEvent at registration and extra times during
invocation, leaves target after initEvent, reports reentrant dispatch as Error,
keeps propagation flags after dispatch, lacks prototype phase constants and
initCustomEvent, and puts isTrusted on Event.prototype. Ferroscript uses target
capture before target bubbling, the standard per-invocation snapshots and
getter reads, InvalidStateError, reset rules, constants and own unforgeable
property. These cases have explicit standard assertions; common behavior and
function metadata use Node-generated stdout. AbortSignal option integration is implemented by item 4. When that group is
disabled, non-undefined signal values fail the brand check.

The three lazy constructor capture scopes are shared
between their global getter, setter and constructor; their bound is three and
lifetime is the runtime. Other method discriminator scopes materialize only
with their prototype. No instance data is captured by these metadata scopes.

### Event inclusion and checks

Cumulative cost after item 3 is **58,963 Wasm bytes and 81,920 native text
bytes (80 KiB)**. Seven paired page visits measure +347,411 instructions
(+0.224%), within the 0.3% total budget. The paired baseline is 155,099,978
instructions and 3,992 faults; all major-fault counts remain zero. Raw samples
are [event-presence.json](web-builtins/event-presence.json). The page's own
Event/EventTarget/CustomEvent definitions replace the lazy globals: a separate
probe confirms the intrinsic prototypes did not materialize. Remaining presence
cost includes metadata/type loading and descriptor setup, rather than dispatch.
This leaves about 0.076 percentage points of instruction budget for later items.

Empty Script after full GC measures 366,304 live bytes with events and 366,424
with web_events=Some(false), on this revision. As in earlier rows, total heap
is affected by global layouts and allocator/shape-cache boundaries; these are
measurements, not a per-class allocation claim. Source metadata sharing also
changes the preceding groups' data placement. Targeted library checks pass
Script default/explicit enable/disable, Browser default exclusion and explicit
override, and complete Test262 omission. All three item scripts pass all three
execution modes (nine checks). No Test262 test runner was invoked.

## AbortController and AbortSignal

Implemented: controller.signal/abort(reason), signal.aborted/reason/
throwIfAborted/onabort, static AbortSignal.abort/any/timeout, and the signal
option of addEventListener. Default reasons are fresh intrinsic DOMExceptions
AbortError (code 20) and TimeoutError (code 23), with implementation-defined
empty messages and the existing stack behavior. Explicit reasons preserve
identity, including null, symbols and objects. Repeated aborts do nothing.

`JavascriptOptions.web_abort: Option<bool>` defaults to None: Script includes
it and Browser omits it. Some(true) opts Browser in; Some(false) omits its
public APIs. This Browser policy is the same integrator assumption as events.
Test262 always omits it. Disabling public events while enabling abort retains
private EventTarget/Event support for the signal; disabling DOMException keeps
private exception support where needed. All options participate in cache and
precompiled-runtime identities. Embedders can instead replace the configurable,
writable globals, and browser embedders normally replace both event/abort groups.

### Dependencies, ownership and collection

The engine's public WeakRef implementation is still strong, so it is not used
for dependency bookkeeping. Each signal owns a cell and a collection sentinel.
Source/dependent links reference cells, not signal objects. A cell holds a strong
signal owner only for a non-aborted dependent with live sources and an abort
listener/algorithm, or an observed pending timeout. This supplies DOM's required
keepalive behavior. Otherwise the cell cannot reach the signal or its listeners.
A signal's sentinel reports its death through existing ferroscript:weak imports
(kind -2); no new host import or rooted signal handle is introduced.

The private native hash registry maps monotonically unique safe-integer IDs to
cells. Death notices unlink both ends of each edge in O(1), clear owner roots,
and delete registry entries; sparse registry storage shrinks, and an empty
registry is released. Root watches are reused for their source object's lifetime,
without retaining that source object. No general WeakRef resurrection/readback
is required: unobserved cells store state without dispatching to an absent
object; observed cells have the required owner. Nested any calls flatten and
deduplicate the ordered root-source sets, preserving dependency order.

All dependent reasons are set before source listeners run. Source abort steps
run before dependent abort steps; signal-bound event listeners are removed by
abort algorithms independently of propagation flags. Once/manual removal also
unlinks its abort algorithm immediately. onabort keeps its original registration
position when changed and has an identity separate from addEventListener using
the same function. Completed dependencies drop every link before callbacks.

Polls run on abort API calls and after the existing promise/timer drain. A zero
pending-watch count avoids host calls for programs that never use dependencies
or timeouts. Stale notifications are drained even after the registry empties.
The host retains at most 64 small queued-cell slots per kind after a burst;
larger empty queues shrink to 16. A pending timeout may retain its small cell
until its task completes; a dead timeout object without dependents skips reason
and event construction when the task runs. Clock hooks should be pure clock
services and need not be consulted for unobserved internal events.

The JavaScript regression proves collection of 10,000 unobserved dependents,
collection after removing an observer, weak source collection, and retention
of an observed dependent until abort, in all three modes. A separate real-GC
heap check keeps one source alive:

| Discarded dependents | Allocated before forced cleanup | Live heap after cleanup | Registry entries | Entry-array slots |
|---|---:|---:|---:|---:|
| 0 | 501,120 | 380,560 | 0 | 0 |
| 1,000 | 1,242,048 | 381,000 | 1 | 30 |
| 10,000 | 3,158,960 | 381,000 | 1 | 30 |

Compilation/native memory is excluded from these guest heap counts. The one
remaining entry is the live source's reusable watch. This is direct retention
evidence, not an inference from reduced allocation traffic.

### Timeout host contract

CLI Script runtimes use the existing set_timeout facility directly: shared-host
timers when enabled, otherwise the documented WASI pollable protocol in
[host-contract.md](host-contract.md#timers). No global setTimeout binding is
required. Hosts that do not implement either facility install a timer hook:

```javascript
void AbortSignal;
JAWSM.setAbortTimeout(function (callback, milliseconds) {
  // Enqueue callback asynchronously after the requested active-time delay.
  myEventLoopSchedule(callback, milliseconds);
});
```

The hook is cached until setAbortTimeout is called again; null/undefined clears
it and releases the closure. A browser opting into these classes normally needs
this hook, using its own event loop and suspension/active-time policy. The
runtime's default timers use host elapsed time and the ordinary task/microtask
drain. They have the same process-liveness behavior as its other timers; Node's
unref behavior is not supplied by the CLI's timer facility.

Timeout uses Web IDL EnforceRange unsigned long long conversion: truncate finite
values, then require 0 through 2^53-1. Fractions are allowed; -0.5 becomes +0.
Invalid range, BigInt and Symbol values throw TypeError. Delays above the
existing host's 10^12 ms timer limit are scheduled in bounded chunks; remaining
milliseconds are stored as an integer so chunking does not lose precision. A
zero delay remains a task, not a synchronous abort.

The timer pool now starts searching at the next known free slot rather than
rescanning the occupied prefix for every timer. A completed pool releases its
backing array before invoking the last callback. IDs of pending timers/waiters
stay stable. Sparse storage while a high-numbered timer is still pending is a
remaining capacity cost of the existing timer protocol.

Node 24 differs from Web IDL by requiring an Array for any, rejecting fractional
or over-uint32 timeouts, using RangeError/Node error codes for some invalid
inputs, and making reason/throwIfAborted/static operations non-enumerable.
Ferroscript follows the standard's iterable sequence conversion (which does not
IteratorClose on a conversion failure), integer conversion and enumerable
members. Standard assertions cover these differences; shared behavior and
name/length metadata match the pinned Node oracle.


### Abort inclusion, budget and checks (round 1)

Cumulative inclusion is **85,146 Wasm bytes and 122,880 native text bytes
(120 KiB)**. Seven alternating warm visits after the integration fixes measure 155,728,235
instructions against 155,117,385 for the paired exact-baseline binary:
**+610,850 (+0.394%)**. This exceeds the +0.3% instruction budget; preceding
batches measured +0.401% and +0.409%, so the overrun repeats. The native text
budget still passes. Paired baseline/candidate page faults are 3,965/3,949,
all with zero major faults. Median sampled RssAnon peaks are 17,868/18,044 KiB.
Raw samples are [final-presence.json](web-builtins/final-presence.json) and the
preceding [abort-presence.json](web-builtins/abort-presence.json). The final
shared runtime Wasm is byte-identical to the preceding item-4 artifact
(SHA-256 c3fef9cc460398a1536330c2dcea13e233afb439be6c5a6585e4c0d2f65b0ea2). Table instruction
percentages use each row's paired baseline, rather than the first row's
separate visit batch; RSS values are medians of sampled peaks.

An opt-in, temporary per-thread hardware-counter diagnostic attributed about
530,000 extra instructions to precompiled runtime loading, 58,000 to
instantiation and 99,000 to release/shutdown, with about 41,000 fewer during
page execution in one warm pair. These phase figures are diagnostic, not
substitutes for process-wide paired perf counters. The page does not
materialize intrinsic event prototypes. Further reductions would need work on
the compiled-runtime loading/type metadata or representation, beyond a local
abort-operation fast path. The diagnostic was removed. Round 1 stopped here as requested. Round 2,
documented below, removes the loading overhead and then implements clone;
Headers remains out of scope.

An empty Script allocates 488,360 guest bytes before GC and retains 369,968
after full GC. With abort disabled on the same revision it retains 366,304.
The inclusion test covers both independent public options, private event support
when only abort is enabled, Browser defaults and overrides, Test262 exclusion,
and shared-runtime placement. The four regressions pass native, threshold-2
tiered and interpreter-only execution (12 checks). A regression also checks that an otherwise collected timeout source still
aborts an observed dependent when its task fires. The separate retention test
performs real guest collections and verifies bounded surviving state for
1,000 and 10,000 discarded dependent signals. Large pending timer delays and
live observed dependents retain the cells/tasks required by their semantics;
there is no unbounded completed-request registry or retained event snapshot.


### Construction paths

The low-level whole-module backend imports the existing ferroscript:js now
service when it has event support but has not installed the JavaScript host
namespace. Shared runtimes already carry this import; no extra host boundary
is added there. Both signature-only and full-body diagnostic unit views reuse
the manifest's immutable runtime data instead of emitting metadata a
second time. The existing static-string backend and full/filtered baseline
regeneration tests cover these paths.

## Validation at the end of round 1

All commands ran in the foreground under a user systemd scope with MemoryMax=24G,
MemorySwapMax=0 and an explicit timeout. Logs remain in the worktree's ignored
target/web-builtins directory.

| Check | Result | Log |
|---|---|---|
| scripts/agent-cargo.sh test --test js_regressions, FERROSCRIPT_JS_VARIANTS=default,unoptimized | 1,544 passed, 0 failed | check-js-regressions-final.log |
| scripts/agent-cargo.sh test --lib | 512 passed, 0 failed, 24 ignored | check-lib-final.log |
| scripts/agent-cargo.sh test --test cli | 21 passed, 0 failed | check-cli.log |
| python3 scripts/agents.py check --path . | exit 0, no warnings | check-agents.log |
| Four item regressions in native, tier threshold 2, and interpreter-only modes | 12 passed | final-modes-checked.log |
| Regenerate the four stdout files using the pinned Node 24.16.0 executable | all four unchanged | node-oracles.log |

The full library check exposed the two construction-path issues described
above; both targeted tests and the complete library check pass after the fixes.
The complete JavaScript suite was rerun after those fixes. No Test262 runner,
adapter, gates or ledgers were changed, and no Test262 campaign was executed.
The four API items have separate commits. origin/main was fetched and merged
as requested (already up to date); no other branch was merged and nothing was
pushed.


## Startup attribution and removal (round 2, part 1)

Constructor laziness was working. A new startup test reads the actual runtime
GC globals after an empty Script: all DOMException constructor/prototype/brand,
event constructors/prototypes and abort constructors/registry are null. They
remain absent until touched. The page's own definitions shadow the lazy globals.
These groups contain no JavaScript prelude, descriptor relocation or class-body
execution at startup. Their small public global descriptors are installed, as
with the codec's lazy constructors.

The price was native module metadata, independent of constructing JavaScript
instances. Relative to 0b99f196, all four groups add 119 functions, 31 globals,
41 canonical Wasm types/recursion groups, 32 native metadata names and 3,434
encoded metadata bytes. Events alone add 57 functions/15 globals/20 groups;
abort adds 34/11/17. All of these types are registered before instantiation,
even for private cold functions, because compiled GC casts, calls and allocation
need canonical engine type IDs. This is inherent in the current single-module,
typed-record representation; it is not a necessary cost of every JavaScript
class. Deferring it would require separating optional bodies/types into modules
loaded on first use, or a representation sharing more existing types.

Opt-in per-thread instruction counters around actual warm-page phases gave:

| Phase | Original baseline | Original all four | Final all four |
|---|---:|---:|---:|
| Program native load | 23,007,055 | 23,000,436 | 22,988,634 |
| Runtime native load | 17,576,427 | 18,106,014 | 16,163,151 |
| Instantiate | 5,528,636 | 5,586,666 | 5,644,054 |
| Top-level execution | 99,566,493 | 99,525,500 | 99,582,287 |
| Store release | 2,496,576 | 2,503,198 | 2,495,536 |
| Command completion/release | 3,731,255 | 3,830,275 | 3,834,837 |

Original columns are a matched warm pair from the initial investigation; final
is the median of three fresh warm visits. The final matched baseline has
17,569,122 runtime-load instructions and 99,616,850 top-level instructions.
Whole-process perf counters below are authoritative; diagnostic marks exclude
their own reporting and do not cover every process-initialization instruction.

A controlled loading experiment used the same native runtime images in fresh
engines to attribute the increase by entry symbol, rather than sampled timing:

| Symbol/path | Baseline instructions | All-four instructions | Increase |
|---|---:|---:|---:|
| Engine::load_code_file / CodeMemory::new+publish | 1,153,533 | 1,167,373 | 13,840 |
| postcard::from_bytes of module/type metadata | 5,192,437 | 5,311,482 | 119,045 |
| Mapped locations and StringPool::use_artifact | 2,810,171 | 2,827,022 | 16,851 |
| TypeRegistryInner::register_module_types | 8,964,829 | 9,330,527 | 365,698 |
| TypeCollection trace/trampoline maps | 162,551 | 174,492 | 11,941 |
| Canonicalization for runtime usage | 264,832 | 272,827 | 7,995 |
| Module/type metadata destruction | 4,039,140 | 4,169,649 | 130,509 |

These are observed marginal ratios for this representation/profile, not
universal constants: about 8,900 registration instructions and 3,200 release
instructions per added canonical type; about 35 decoding instructions per
additional encoded metadata byte. The latter includes function/global/type
records, so it cannot all be charged independently to each function. The
map/publish increase is only about 116 instructions per added native-text KiB
(120 KiB here); a larger executable mapping is not the main cost. This Cargo
profile enables debug assertions, so production release ratios may differ.

The contained removal is StringPool's per-load hash-index construction. Native
images now contain a sorted permutation of existing Atom IDs. The loader checks
UTF-8, boundaries, ID range and strict ordering, then uses the mapped index.
It preserves Atom identities and export ordering. Appended names use the normal
mutable hash index; old artifact formats retain their general fallback.
Repeated immutable-name lookups use a 32-slot, direct-mapped atomic cache of
hash fragments and Atom IDs, with a full string equality check. No query string
or object is retained. Its lifetime is the pool, cloning resets it, and any
nonempty image replacement must preserve every Atom's name. Platforms without
64-bit atomics use the uncached sorted lookup.

The sorted-only prototype reduced name installation from about 2.83 million
to 892,042 instructions, but repeated binary searches added about 414,000
top-level instructions. The bounded Atom cache removed that recurring penalty.
It adds 256 fixed host bytes per pool; the artifact adds 25,720 mapped bytes
for 6,429 names and avoids the runtime name hash table's roughly 40 KiB of raw
buckets/control storage. Allocator rounding/retained pages are not inferred
from this allocation reduction: resident measurements are recorded separately.
The runtime Wasm and its native text are unchanged. All temporary instruction
counter instrumentation was removed.

Seven alternating whole-process visits measure 153,900,494 candidate versus
155,123,205 baseline instructions: **-1,222,711 (-0.788%)**, below the requested
+0.1% ceiling. Page faults are 3,945 versus 3,966, with zero major faults.
Median sampled RssAnon peaks are 17,596 versus 17,676 KiB. Empty Script remains
488,360 guest bytes before GC and 369,968 live bytes after GC. This improves
shared loader work; it does not claim that the remaining 41 GC types are free.
Raw [presence](web-builtins/startup-presence.json) and
[phase/symbol attribution](web-builtins/startup-attribution.json) are preserved.

The six targeted metadata/laziness checks pass, including old/new artifact
formats, Atom ordering, append/clone independence, image-owner lifetime,
corrupt-index rejection, concurrent colliding queries and GC type reloads.
The vendored patch and provenance were refreshed; replay against pristine
wasmtime-environ 50.0.0 reconstructs the changed string_pool.rs exactly.

### Base64 block-wise follow-up (analysis only)

The shared kernel still classifies sextets and reads/writes individual GC-array
bytes: btoa writes four alphabet bytes per three input bytes, while atob does
validation, shifts and checked stores for each quartet. Flat Latin-1 btoa input
is reused directly; wide strings require validation and narrowing, and atob's
Latin-1 output must remain a binary string rather than UTF-8. A block-wise
version would validate/classify 16–48 bytes together, pack/unpack whole blocks,
and fall back for whitespace, padding, invalid units, wide strings and partial
destinations. SIMD needs contiguous linear/external storage; GC-array storage
would need packed scalar operations or staging with an extra copy. Choosing
between those requires measuring the copy cost, as with the codecs' ASCII
paths. No base64 code or throughput numbers changed in this round.

## structuredClone (round 2, part 2)

`JavascriptOptions.web_clone` defaults to true in Script and Browser; Test262
forces it off. It occupies bit 18 of the shared runtime/unit/precompiled cache
identity. Setting it false removes the operation, its two record types, helpers
and metadata. Rebuild precompiled runtimes after changing the option. As with
base64, the global is an ordinary writable/configurable/enumerable function.
Name/length metadata uses the existing lazy builtin slots. There is no
prototype, graph table or graph frame at startup. Its length is 2, matching
pinned Node 24.16.0; it requires the first argument and rejects construction,
following the Web IDL operation rather than Node's constructible JavaScript
function.

The graph walk is native Wasm, precompiled with the runtime, rather than a new
JavaScript prelude. It follows [HTML structured serialization and transfer](https://html.spec.whatwg.org/multipage/structured-data.html#structuredserializeinternal).
An explicit DFS frame chain preserves observable getter order without native
recursion proportional to graph depth. One per-call identity map preserves
cycles and repeated references, including relationships between views, buffers,
Map keys/values, Set entries and Error causes. Input objects are never globally
rooted by clone. Source identity hashing uses the engine's existing hidden
identity mechanism; numeric array fast paths allow its otherwise empty map.

Supported values are:

- Undefined, null, booleans, numbers (including negative zero and NaN), strings
  and BigInt; Boolean/Number/String/BigInt wrapper objects with intrinsic
  prototypes and independent wrapper identity.
- Date and RegExp, using internal data rather than user methods or replaced
  globals. RegExp lastIndex resets to zero. Extra properties on these objects
  and wrappers are omitted as specified.
- Fixed and resizable ArrayBuffer, all twelve typed array kinds (including
  Float16 and BigInt views), and DataView. Buffer copies use bulk byte/linear
  copies; packed i32/i64 backing arrays stay packed and use array.copy.
  Two views of one input buffer refer to one cloned buffer. Resizable maxima,
  fixed versus length-tracking views, offsets and out-of-bounds rejection are
  preserved. Source buffers and ordinary cloned buffers remain independent.
- Fixed/growable SharedArrayBuffer: a fresh wrapper shares the original block
  handle and live length header, including when reached through multiple views.
  This synchronous API remains in the same agent/cluster; it introduces no
  cross-cluster transport. The existing shared-memory host capability is
  required to create these inputs (see [shared-memory host contract](atomics.md)).
  A browser embedder must provide that capability only in an isolated cluster;
  this runtime does not create browser settings objects or grant isolation.
  SharedArrayBuffer cannot appear in the transfer list.
- Arrays with holes, enumerable own string properties and the original length;
  plain objects, null-prototype objects and class instances become ordinary
  objects. Symbols and non-enumerable properties are omitted. Enumerable names
  are snapshotted, own presence is rechecked and getters are invoked in DFS
  order; deletions/additions and descriptor changes follow that algorithm.
  Own data properties are created without inherited setters, including
  `__proto__`. Dense primitive-cell arrays use array.copy after a primitive
  scan; numeric-storage arrays copy their f64 storage directly. Object arrays
  and accessor arrays use the general walk.
- Map/Set with insertion order and stable entry snapshots before child getters
  run. All seven native Error names, own data message (ToString), own data cause,
  and the engine's stack string. Error accessor message/cause are ignored;
  name is read before message and stack. AggregateError/SuppressedError fall
  back to Error, as the current algorithm and Node do; their extra fields are
  not serialized. DOMException uses its private name/message serialization
  rather than user getters or Error treatment. The private weak brand collection
  is agent-wide, so foreign-realm exceptions remain identifiable; constructors
  and result prototypes remain per realm.

Functions, symbols, boxed symbols, proxies, promises, weak collections/refs,
iterators, Intl/Temporal internal objects and unlisted platform objects throw
an intrinsic DOMException named DataCloneError (code 25). Disabling or replacing
the public DOMException binding does not replace this private intrinsic. Error
stack representation follows [error-stack.md](error-stack.md); an own/custom
stack getter/string is observed and a non-string becomes undefined. Native
allocation and maximum-size limits remain the engine's existing limits.

The transfer dictionary and iterable sequence are converted before serialization.
Invalid/duplicate transferables fail before graph getters; detached checks and
actual transfers happen after successful serialization, in list order. Thus a
serialization failure leaves buffers attached, a getter can change storage
before transfer, and an error on a later transfer can leave an earlier buffer
already detached. Owned storage moves without a byte copy; all old views see
the detached source and cloned views refer to its new owner. Host-provided
ExternalBytes have a detach key and throw TypeError on attempted transfer;
cloning them uses the existing bulk copy-out hook. There is no new host import.

Browser embedders may replace the global to add serialization for their own
platform objects. This implementation deliberately has no generic user-visible
serializer callback: arbitrary JavaScript classes stay ordinary objects. To
switch clone off, set web_clone=false; assign or define the global to replace
it. The Browser default assumes DOMException/base64/clone here and tree-aware
events/abort from the embedder, as in the original brief.

### Clone measurements and validation

Clone adds **5,139 Wasm bytes and 16,384 native text bytes (16 KiB)** to the
completed part-1 build. Seven alternating final visits measure 154,006,029
versus 153,869,617 instructions: **+136,412 (+0.089%)**, within its +0.1%
allowance. Two earlier 2 ms-sampling batches measured +0.081% and +0.084%.
The final paired page-fault medians are 3,920/3,922 (clone/four groups), all
major-fault counts zero. Empty Script allocates 490,000 bytes before GC and
retains **371,608 bytes**, +1,640 over the four-group build.

The 2 ms RSS sampler gave inconsistent peaks: 17,100/18,296 KiB in one
four-group/clone pair and 17,144/17,148 in the repeat. Sampling every 0.2 ms
captures the short peak consistently: **18,356/18,380 KiB**, with respective
ranges 18,336–18,380 and 18,352–18,384. This is why the benchmark now accepts
--sample-interval; the default remains 2 ms for reproducing the older rows.
The difference between sampled medians is 24 KiB, not the first batch's
apparent 1.2 MiB. These remain sampled lower bounds, not exact accounting.

A separate final paired comparison against the exact original binary measures
**154,008,645 versus 155,105,074 instructions (-0.707%)**, 3,922/3,916 faults
and 18,368/18,308 KiB peak RssAnon at 0.2 ms. All five groups together add
90,285 Wasm bytes and **139,264 native text bytes (136 KiB)**, and 3,536 live
startup heap bytes relative to the original. The native-text total fits even
the original 150 KiB allowance. Raw [incremental presence](web-builtins/structured-clone-presence.json),
[original-baseline presence](web-builtins/all-presence-round2.json),
[2 ms diagnostic](web-builtins/structured-clone-presence-2ms.json) and its
[repeat](web-builtins/structured-clone-presence-repeat.json) preserve all visits.

Median instructions per input element, byte or node:

| Input per clone | Clones per process | Unit | Ferroscript native | Node 24.16.0 |
|---|---:|---|---:|---:|
| 1,000-number array | 2,048 | element | 4.399 | 327.715 |
| 100 KiB ArrayBuffer | 8,192 | byte | 0.1893 | 0.6648 |
| 10,000-node nested object graph | 16 | node | 4,850.57 | 5,553.36 |

The buffer batch was increased to amortize Node's noisy startup subtraction
and include sustained allocation/GC. A short 512-clone batch measured
0.2167/0.2259 instructions per byte, with Node samples 0.202–0.257; the longer
batch's Node samples are 0.649–0.667. Allocation/GC regimes matter, so these
are whole-operation counts rather than isolated memcpy-kernel claims. Raw
[final samples](web-builtins/structured-clone-bench.json) and
[short-buffer samples](web-builtins/structured-clone-bench-short.json) include
checksums and iteration counts; benchmarks/web-builtins/clone.py reproduces the
final driver.

The three benchmark inputs are a 1,000-number array, a 100 KiB ArrayBuffer and
a balanced binary object graph of exactly 10,000 nodes. Node is given the same
values and checksums. Three native/Node N-minus-zero instruction samples use
CPU 16 and warm caches, with compilation/startup/setup subtracted; they include
allocation and collection during the clone loop. These are instruction counts,
not elapsed-time claims. Raw samples and reproducible drivers are kept with
this document. A 10,000-deep chain is a separate engine-only regression, not
the Node comparison, since Node's recursive serializer has a depth limit.

No serialized intermediate object graph is built: destination shells plus
snapshots, identity entries and frames are the temporary state. Peak work is
proportional to visited graph size; Map/Set snapshots also include tombstoned
capacity up to their used-entry count. Ordinary property names reuse the
existing bounded immutable shape-name cache; no new cache is introduced.
GC checks with one input and clone retained measure 372,360 live bytes after
0, 1,000 and 10,000 discarded clones, showing no accumulating graph roots.

Pinned Node differs on unlisted platform objects such as TextEncoder and
Event: it clones them as empty objects. Ferroscript rejects them per their
non-serializable platform brands. Standard-only assertions also cover delayed
detached-transfer validation, partial transfer completion, Error-message
ToString order, out-of-bounds/resizable views and non-constructibility; shared
behavior uses Node-generated stdout; native reflection is asserted separately.

### Final checks for round 2

Each command ran in the foreground in a systemd user scope with MemoryMax=24G,
MemorySwapMax=0, an explicit timeout and a log under target/web-builtins/round2.
The JavaScript suite selected both default and unoptimized configurations.
No Test262 campaign, runner, adapter or ledger was used or changed.

| Check | Result | Log |
|---|---|---|
| scripts/agent-cargo.sh test --test js_regressions | 1,546 passed, 0 failed | final-js-regressions.log |
| scripts/agent-cargo.sh test --lib | 518 passed, 0 failed, 24 ignored | final-lib.log |
| scripts/agent-cargo.sh test --test cli | 21 passed, 0 failed | final-cli.log |
| python3 scripts/agents.py check --path . | exit 0, no warnings | final-agents.log |
| Five item regressions in native, threshold-2 tiered and interpreter-only modes | 15 passed | final-modes.log |
| Pinned Node stdout for all five items | five exact matches | node-oracles.log |

The library checks include lazy startup globals, native name-index lifetime,
validation and concurrent collisions, every option/variant combination,
private DOMException support, bounded abort/clone retention, and foreign-realm
DOMException brands and clone result prototypes. The cross-realm host fixture
runs the host-only block of structured-clone.js with an additional Script
realm; it does not invoke the Test262 executor.

Final path review: clone has no global graph state; bulk paths avoid boxing
numeric arrays or narrowing packed buffers; transfers move owned storage;
views share one cloned owner. Map/Set entry snapshots use bulk copies and can
include tombstones, bounded by the existing collection shrink policy (below
one-quarter full). The ordinary object path still allocates destination objects,
identity entries and frames and performs own-presence/Get checks per key.
These are included in the graph measurements, not hidden as setup costs.


## Native reflection correction (round 3)

Removed the third-party implementation text, its generator and license file,
the JSON loader, UTF-16 text/descriptor segments, negative Function.source
address interpretation, all five source-wrapper helpers, and the source-index
parameters and metadata operands in the native class factories. No source-only
build dependency remains. The normal positive source-descriptor path for
JavaScript-defined functions is unchanged. TextEncoder/TextDecoder already use
the native formatter; their implementation is unchanged and their constructors,
getters and methods are covered by the reflection assertions.

Observed examples are `function atob() { [native code] }`,
`function DOMException() { [native code] }`, and
`function get name() { [native code] }`. The five regressions assert the exact
common native format for every own constructor/static/prototype function,
getter and setter, plus lazy global accessors and Event's own isTrusted getter.
Node's JavaScript implementation is no longer printed or hashed: Node produces
only the shared check marker while engine-only assertions verify native
reflection. All five stdout files were regenerated with the pinned Node binary.
An audit of all 46 former implementation strings finds none in the changed
working-tree files or the newly generated runtime, in UTF-8 or UTF-16.

Seven alternating warm visits, tiered/default threshold, CPU 16, compare the
all-five-groups build at a67fa166 with the corrected build:

| Measure | Before | Native reflection | Change |
|---|---:|---:|---:|
| Runtime Wasm bytes | 1,817,240 | 1,760,297 | -56,943 |
| Runtime native text bytes | 8,507,392 | 8,507,392 | 0 |
| Complete native artifact bytes | 12,652,768 | 12,594,608 | -58,160 |
| Warm-page instructions | 154,015,081 | 153,936,970 | -78,111 (-0.051%) |
| Page faults | 4,044 | 4,000 | -44 |
| Sampled peak RssAnon KiB | 18,372 | 18,364 | -8 |

Native text is reported at its existing page-aligned ELF section size; the
removed implementation text was data, and the complete image shrinks. A
separate paired comparison against exact 0b99f196 measures 155,120,921 versus
153,959,943 instructions: **-0.748%**. Baseline/candidate faults are 4,005/3,916
and sampled RssAnon peaks are 18,316/18,360 KiB (0.2 ms sampling); all major
fault counts are zero. Source removal introduces no startup object or cache.
The runtime's existing build identities invalidate the old artifacts; embedders
should regenerate precompiled runtime packages.

Raw [before/after samples](web-builtins/native-reflection-removal-presence.json)
and [original-baseline samples](web-builtins/native-reflection-baseline-presence.json)
include every visit and artifact size. Earlier table rows are historical;
the final native-reflection row describes the current all-five runtime.


Empty Script now allocates 486,992 guest bytes before GC and retains 368,600
bytes after GC, both 3,008 bytes below the previous build. These totals include
the existing runtime-name storage/layout effects; they are measurements, not
an attribution of all 3,008 bytes to source descriptors. Clone retention remains
bounded: 369,352 live bytes after 0, 1,000 and 10,000 discarded clones with one
input and clone retained.

All checks ran once on the final implementation, sequentially, in foreground
systemd user scopes with MemoryMax=24G, MemorySwapMax=0, timeouts and logs in
target/web-builtins/round3:

| Check | Result | Log |
|---|---|---|
| Five item tests, native / tiered threshold 2 / interpreter-only | 15 passed | modes.log |
| scripts/agent-cargo.sh test --test js_regressions, default and unoptimized | 1,546 passed, 0 failed | final-js-regressions.log |
| scripts/agent-cargo.sh test --lib | 518 passed, 0 failed, 24 ignored | final-lib.log |
| scripts/agent-cargo.sh test --test cli | 21 passed, 0 failed | final-cli.log |
| python3 scripts/agents.py check --path . | exit 0, no warnings | final-agents.log |
| Pinned Node stdout regeneration | all five produced successfully | node-oracles.log |
| Direct native reflection / text codec inspection | expected native forms | native-reflection.log |

No Test262 campaign was run, and no runner, adapter, gate or ledger was changed.
