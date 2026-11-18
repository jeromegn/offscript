# WebAssembly JavaScript Promise Integration

The default build exposes `WebAssembly.Suspending`, `WebAssembly.promising`
and `WebAssembly.SuspendError` through the lazy namespace. A promising call
uses the owned continuation service, with Wasm stack references parked in the
awaited Promise's reaction between turns. The sections on the owned service
and its initial measurements describe the earlier substrate-only round.

## Design and cost model

The original first-hour decision was isolated guest continuations. The ordinary
Engine still rejects continuation instructions and retains compiler inlining.
A private CodeBuilder opt-in enables continuation validation only for a trusted
adapter and selects a separate, lazy, non-inlining compiler. Author code cannot
select this mode. Private modules bypass disk caches and cannot be serialized;
ordinary cache compatibility and generated runtime bytecode are unchanged.

Host fibers were rejected for this slice. `call_async` retains Rust Store and
rooting scopes across suspension, preventing the same Store from executing the
jobs needed to settle an awaited promise. Erasing that borrow is unsound. The
guest route uses the existing x86-64 Unix Rust/assembly stack implementation;
no new C dependency is introduced.

Ordinary programs allocate no adapter, private compiler/context, provenance
registry, activation record, continuation-ID table, or continuation stack. Only
empty native headers/pointers exist. Private compilation starts at the first explicit use of the Rust
service or a JSPI adapter. Neither ordinary
module loading nor namespace creation initializes the private backend.

The initial module serialization enum was removed. Ordinary modules keep their
original boolean serialization field. Private code is marked non-serializable
and authenticated by a weak code-identity registry in the cold compiler sidecar.
The optional continuation-ID table was also removed from the hot GC record:
its layout matches main, and a Store-owned optional box is populated only when
a non-null continuation is actually stored in the GC heap. Private adapters
forbid this heap-storage route altogether. Null references do not create it.

## Ownership, limits and release

| State | Owner / index | Bound and release |
| --- | --- | --- |
| Lease slots and admission token | Store; weak leases; lexical saved/restored token | 32 handles; nested start/resume restores the outer token on return, trap or panic |
| Continuation descriptors and owner records | Same Store; aligned slots with affine revisions | 32 stable descriptors, recycled on completion/cancel; stale references trap |
| Guest locals and yielded payloads | Same descriptor / moving-collector stack maps | Released on completion, explicit cancel, abandonment cleanup, or Store teardown |
| Stack mappings | Store | 64 MiB usable bytes; default 2 MiB/stack plus one guard page; minimum 512 KiB with 256 KiB native bridge headroom |
| Private compiler and provenance | Engine; weak `EngineCode` identities | Created only on private compilation; 128 live private module identities; dead entries recycled; weak entries retain no code or realm roots |
| Heap continuation IDs | Store; IDs inside the same Store's GC heap | Lazy optional table; legacy vendor route, prohibited in private adapters |
| JSPI reaction and GC snapshot | Awaited Promise or its queued job | One affine token per suspension. The collector traces snapshot values as ordinary heap edges. |

The grammar is bounded before native compilation: 64 KiB input, 128 types,
64 functions, 32 parameters/results per signature, 32 globals, one function/
external-reference table with maximum 64 entries, and 16 tags. No linear
memories, GC aggregates or continuation-valued function/tag signatures.
Block-local continuation types remain available. Native text is capped at
256 KiB/function and 1 MiB/module even if the general code-limit setter is
called later with larger limits. The private signature ABI currently supports
numbers and abstract references, not arbitrary concrete-reference parameters.

The supplied adapter instance and its imported host functions retain ordinary
Wasmtime instance/code lifetimes. The lease does not automatically retire that instance. The facade bounds and
pools its control adapters. Embedders can use the existing unsafe raw-handle
retirement contract for their own adapters. The memory probe holds the same fixed pool of
32 instances in every cohort, separating that cost from stack mappings. The
64 MiB mapping limit does not include compiler/code/instance metadata or guest
objects retained by live frames.

Dropping a lease is lazy abandonment; cleanup runs before GC, the next owned
operation, or Store destruction. `usage` is read-only, so tests observe an
abandoned mapping before GC and its absence afterwards without the observer
performing cleanup. Cancellation allocates no temporary slot vector.

## Boundary and tracing protocol

The private compiler opt-in is unsafe and requires a fixed template: only
`OwnedContinuation::call` creates/resumes its continuations; continuation values
stay private; every `suspend` immediately follows a boundary gate that has
returned from Rust. The gate rejects Rust-to-Wasm re-entry and all modules
outside the admitted isolated-author list, including the ordinary JS runtime.
It walks at most 512 frames. An identity-only module/function lookup avoids
constructing stack-trace names or symbolizing DWARF per suspension.

The native launch frame holds raw pointers/scalars, not `&mut VMHostArray`, a
mutable payload slice, a Store borrow, or a Rust rooting scope across the guest
call. Its return writes through the raw header pointer. The lease keeps native
code/contexts valid. Wasmtime saves native trap/stack-limit state and traces
suspended frame/payload slots under copying, compacting and generational GC.

Private `cont.new` entry functions require array-call trampolines even when
unexported; only private compilation bypasses the ordinary exports-only filter.
A regression covers the non-exported case. Call/type validation and Store IDs
reject foreign handles before entering guest code.

## Realms, retirement and ESM

`realm_cache_metadata_ownership_pairs` covers the Rust state as well as the
Wasm global classification. An activation starts in A, then B is created and
made current. The same private code also admits a fresh instance in B. A's
activation resumes twice under B with GC between turns; its scope-bound
callback executes with A's policy identity, and B's current realm/call budget
are restored. Activation counts and slots are not realm-banked.

`owned_continuations_protect_units_and_release_abandoned_realms` exercises the
Browser fixture in eager, interpreter-only and tier-up modes. A closure captured
from a child realm is held only on the suspended guest stack. Script maintenance
runs, the activation resumes and calls the closure, and its captured value is
still 42. The test suspends again, drops the lease and runs maintenance.
`gc_retaining_paths` shows the child reachable through `continuation stack/payload`
into Function/scope fields before abandonment; afterwards only the parent
`fs_realm` root remains. No raw script-entry handle escapes the rooting scope.

Suspended native frames participate in both `instances_on_stack` and the unsafe
release census. A live/fresh lease protects its admitted module code before a
frame exists. Main's instance retirement, cache-global unregistration, and
module-code ownership rules are preserved. Another test installs tier-up units
and exercises same-batch/published direct calls and changed live closure scopes
while author frames are suspended.

The ESM test uses the actual `ModuleAnswer::Wasm` loader. Its loaded author-GC
export calls the private suspension function through a table, suspends twice,
and preserves an i64 local and a traced author struct across GC. This probe exercises the lower service through ESM. The public test below
covers a promising export loaded through ESM. Author compilation now sets the
admission marker for scalar-only JS API modules too. The registry still isolates
only recursive type groups containing author GC aggregates.

## Embedding API

Existing embedding signatures are unchanged. Added vendored APIs are:

```rust
unsafe fn CodeBuilder::ferroscript_owned_continuations(&mut self) -> &mut Self;
fn OwnedContinuation::new(store: impl AsContextMut,
    adapter: Instance, entry: u32, authors: &[Module]) -> Result<Self>;
fn OwnedContinuation::call<T: 'static>(&self,
    store: impl AsContextMut<Data = T>, func: &Func,
    params: &[Val], results: &mut [Val]) -> Result<()>;
fn OwnedContinuation::cancel(&self, store: impl AsContextMut) -> Result<()>;
fn OwnedContinuation::check_current_suspend_boundary(store: impl AsContextMut)
    -> Result<()>;
fn OwnedContinuation::usage(store: impl AsContext) -> OwnedContinuationUsage;
```

These are Store-bound owned handles, not borrowed futures with erased lifetimes.

## Presence investigation

Historical `c0e76e0a` release receipts reported about +0.55% empty startup;
boxing the unused compiler and disabling the feature did not resolve those
receipts. They are retained under `target/wasm-jspi-final`. A fresh matched
single-CLI release build against `49bce6c5` measured the existing enabled service
at +0.0331% empty / +0.0056% page (31 alternating pairs). Its reference was
21.723M instructions, not the earlier 21.605M. This does not establish the
historical gap's exact cause and is not claimed as a JSPI saving.

The first lazy version put an optional pointer in `GcStore` and regressed to
+0.0894% / +0.4400%. Preserving the GC record layout by moving that cold state
to Store storage recovered +0.0258% / +0.0039% (31 pairs). Thus allocation
laziness alone was insufficient; native record layout matters too. The final
comparison below refreshes the reference again after shared memories landed.

### Final matched release receipt (17 November 2026)

Reference: `c73f0435` (main including ESM, realm retirement and shared memories).
Candidate: `35c9aba5` source, default features, service enabled. Both are single
CLI release builds through `scripts/agent-cargo.sh rustc --profile release
--locked --offline --features test262-cache --bin ferroscript`, under the shared
build lock and 24 GiB scope. No feature environment switch was used. The final
patch packaging and this note do not change executable source.

For presence, pin core 3, use a separate 0700 cache per executable/workload,
discard two warming runs, then take 101 alternating whole-process pairs using
`perf stat -e instructions:u`. Both run `run --tiered` at the default threshold.
Each process has an 8 GiB scope and 300 s timeout. Load averages during the
pairs ranged 7.98–9.90. These improvements are the matched observation, not a
claim to have attributed the historical reference gap above.

| Workload | Main median instructions | Candidate median instructions | Paired change | Paired median bootstrap 95% interval |
| --- | ---: | ---: | ---: | ---: |
| Empty | 21,757,988 | 21,385,151 | −1.7132% | [−1.7200%, −1.7090%] |
| Warm page | 123,136,650 | 122,736,193 | −0.3249% | [−0.3255%, −0.3242%] |

Both satisfy the +0.05% budget with the service enabled by default. Seven
ordinary output modules (minimal plus Zoo) are byte-identical to main. The
unstripped release executable is 104,376,088 bytes against 104,584,688 bytes
(−0.20%); this includes debug/file-backed sections, not just live runtime code.

Separate memory runs take nine alternating pairs and discard the first pair.
They enable the existing load snapshots; these diagnostics are absent from
instruction measurements. At top level, `/proc` RssAnon reports 3.8 MiB for
both empty executables and 15.8 MiB for both page executables. Summing smaps
`Anonymous` resident pages gives the finer-grained comparison below; ranges
overlap and do not demonstrate a feature allocation.

| Workload / phase | Main anonymous KiB median [range] | Candidate anonymous KiB median [range] |
| --- | ---: | ---: |
| Empty / instantiate | 3,324 [3,308–3,328] | 3,314 [3,304–3,324] |
| Empty / top level | 3,900 [3,884–3,904] | 3,890 [3,880–3,900] |
| Page / instantiate | 7,718 [7,712–7,740] | 7,724 [7,716–7,732] |
| Page / top level | 16,128 [16,120–16,144] | 16,134 [16,128–16,140] |

### Suspended memory

`examples/wasm_jspi_memory.rs` is an original trusted private adapter, not
third-party code. Five fresh processes per cohort, pinned to core 14, hold the
same pool of 32 instances, vary only the number of leased suspended stacks,
and read RssAnon and smaps Anonymous before suspension, while pending, after
cancel+GC, and after Store teardown. The N=0 cohorts add zero pending bytes.
The measured increase in RssAnon is:

| Recursive frames | 1 activation, KiB | 8 activations, KiB | 32 activations, KiB | After cancel/teardown for N=32, KiB |
| --- | ---: | ---: | ---: | ---: |
| 0 | 4 | 32 | 132 | 8 |
| 128 | 16 | 128 | 516 | 8 |
| 384 | 40 | 320 | 1,284 | 8 |

All five RssAnon samples agreed for each cell. The precise smaps increments
agreed except one extra page in some N=32 samples. N=1/8 returned to their
pre-suspension anonymous levels after cancel; N=32 retained 8 KiB of bounded
metadata/allocator capacity. All stack mappings were gone, including after
Store teardown. An activation reserves 2 MiB usable virtual stack plus a guard
page even when only 4 KiB is resident; 32 reserve the full 64 MiB usable budget.
Resident use depends on stack depth and retained guest objects, not just count.

This small probe's ordinary Engine setup added a median 24 KiB RssAnon,
private compilation another 444 KiB (range 444–448 KiB). The instance pool used
already committed allocator pages in this measurement; that does not make
instances free. These are post-phase retained observations, not peak compiler
workspace, and not a prediction of a future JS facade's complete footprint.

### Gate and conformance

The gate passed with score budgets explicitly set to 5% (including identical
outputs) and compile CPU to 15%, retaining its 3% instruction and 2% output
budgets. Five score repetitions, three compiles and two instruction repetitions;
cores 2,3;
load average 39.07 at start and 9.87 at finish. Instruction changes are tiny;
timing results are secondary on this shared host.

| Zoo workload | Executed instructions change | Best score change | Compile CPU change |
| --- | ---: | ---: | ---: |
| raytrace | +0.0008% | +0.36% | +7.32% |
| richards | -0.0003% | +1.28% | +8.84% |
| navier-stokes | +0.0013% | -0.40% | +0.13% |
| deltablue | +0.0003% | +1.65% | -7.09% |
| splay | +0.0015% | +2.51% | -6.43% |
| crypto | -0.0140% | +0.27% | -5.98% |

Compile instructions fell 0.04–0.27%; all seven output sizes and SHA-256s
were unchanged. The gate's whole-process compile peak RSS rose 3.1–4.3%.
That metric includes file-backed pages. A follow-up of five alternating minimal
compiles sampled the exact spawned process tree's RssAnon every millisecond:
main median peak 78,560 KiB [78,504–78,768], candidate 78,644 KiB
[78,496–78,684]. It did not reproduce a multi-megabyte anonymous increase.
Sampling is not an exact high-water mark.

The local WPT snapshot remains `daaca7cb`, copied from the supplied checkout.
Run `python3 benchmarks/web-assembly/wpt.py --checkout target/web-assembly-wpt
--binary CLI --realm-binary REALM_HOST --include-esm --out DIR` with the existing
`FERROSCRIPT_MODULE_CONTENT_TYPES` fixture MIME map. Both CLI/realm hosts were
built with the wrapper's test262 profile; this is a profile name, not a Test262
run. All runnable files are included; three browser-only HTML drivers remain
unsupported by this host.

| Assertions | Main passed / failed | Candidate passed / failed |
| --- | ---: | ---: |
| JSPI | 1 / 20 | 1 / 20 |
| Complete hosted suite | 1,303 / 22 | 1,303 / 22 |
| ESM | 35 / 0 | 35 / 0 |
| Memory | 72 / 0 | 72 / 0 |

Comparing individual PASS lines by source file lost no passing assertion and
added none. No pending assertions, setup failures or timeouts. In this substrate-only receipt the public API still had twenty failures.
The other two failures are existing IDL expectations. No expectation list was edited.

### Checks

Every build/check ran sequentially with foreground timeouts and scoped memory;
no Test262 was run. Default features were enabled throughout.

| Check | Result |
| --- | --- |
| `scripts/agent-cargo.sh test --test js_regressions` | 884 passed |
| `scripts/agent-cargo.sh test --lib` | 660 passed, 31 ignored; includes 17 owned-continuation tests plus realm ownership coverage |
| `scripts/agent-cargo.sh test --test cli` | 28 passed |
| Interpreter corpus, threshold 2 + encode checking | 1,768 cases, 9,384 compilations, zero failures; 675.5 s |
| Interpreter corpus, threshold inf + encode checking | 1,768 cases, zero failures; 162.6 s |
| `python3 scripts/agents.py check --path .` | Passed |
| Strict performance gate against main | Passed |
| Verified upstream archive + vendor patch replay | All 66 modified/added file checksums match |

The patch replay also restored an existing omitted `InstanceId: Hash` hunk to
the generated vendor patch; actual source was already correct on main. No new
shared-memory source change was made to repair the patch representation.

Reproducibility receipts, binary hashes, raw pairs, caches, gate, WPT logs and
memory cohorts stay under `target/wasm-jspi-presence/`. Older interrupted-round
receipts remain under `target/wasm-jspi-final/`. The matched release SHA-256s are
`301ece262b4584f0ff876032d8e8cdd4db73b9a9bf240da5484b4657f51c9046` (main) and
`ace0ad542796ea105b62a9a72c4a9301323b04f9ba8ea1af7c9a3dd2e7d568d4` (candidate).

## Public API

The lazy namespace installs the constructors and method with the existing
native function metadata. All three have arity one and writable,
configurable namespace properties. `promising` is enumerable and the two
constructors are non-enumerable. `Suspending` brands an opaque marker
holding its callable. Import normalization validates that brand for both instance and
ESM linking. `promising` validates the Wasm export and uses its native index
and signature metadata for the resulting function's name and length. The
returned function rejects constructor calls. `SuspendError` inherits from
`Error` and uses the active realm's error prototype.

A promising call creates its intrinsic result Promise and enters the native
export synchronously on a private guest stack. One Store-owned control
module supplies start, resume and exception-resume entries. A shared,
typed bridge per signature marshals values and calls the native target in
Wasm. The suspension import adapter calls the JS callback and converts its
normal return with the intrinsic Promise resolver. The final host boundary
check verifies that the paused frame range contains only admitted author or
trusted private Wasm code. The host call returns before the `suspend`
instruction. An unwrapped export or a call through a JS re-entry receives
`SuspendError`, which an author module can catch with `JSTag`.

The pinned conformance suite and Node 24 with `--experimental-wasm-jspi`
await a plain return value as well as a Promise. The published JS API algorithm
applies `PromiseResolve` then awaits on normal completion. The proposal's
overview describes a shortcut that differs from that algorithm. Wrapper
names and lengths follow the pinned Node oracle. Boundary checks happen at
the attempted suspension, also matching that implementation. An abrupt JS
completion throws into Wasm without a settlement job.
[WebAssembly JSPI algorithm](https://webassembly.github.io/js-promise-integration/js-api/#creating-a-suspending-function)

## Reaction ownership

A suspended native frame normally owns its stack-map roots. For JSPI, that
would let a callback retaining its own awaited Promise keep the reaction and
lease alive forever. The JSPI transition enumerates the suspended stack and
payload GC slots, allocates a private array, copies those GC edges under
`AutoAssertNoGc`, then clears the native slots. The collector traces the
array from the reaction as ordinary heap objects, including externref and
exception values. Only trusted host code reads it. Stack-map slot locations
stay valid as long as the lease owns the stack. Resume takes the one-use
lease out of the reaction's token and restores the GC references after
conversion of the input value. Root values may have moved while parked.

The reaction is attached with the intrinsic Promise machinery. Fulfillment
resumes with the converted value. Rejection resumes by throwing the original
exception reference or a JSTag-wrapped JS value. A second suspension gives
ownership to a fresh reaction. At completion the runtime settles the result
Promise and releases the lease. If the awaited Promise and its reaction
become unreachable, GC finalizes the token and the Store releases the stack
at the end of the same collection. The returned Promise can remain live
through that collection. Ordinary import callbacks retain their existing
author-instance lifetime, so values independently reachable through a live
import callback remain live by the usual JS rules.

The slots, adapter instances, tag and indexes are Store-owned. The reaction
closure belongs to the promising wrapper's realm. The interpreter and tier-up
remain on the active JS stack, so their frame records and feedback pointers
are never parked or copied. `fs_call_explicit` establishes the realm and
strict state for each native wrapper and reaction callback, and restores the
caller's current function, home object, strict state and realm on return or
JS throw. The job restores the parked JS call budget and Rust boundary depth
for its activation, then restores those of the job's caller. Wasmtime keeps
trap boundaries and native stack limits per stack. Settlement consumes the
pending exception before re-entering JS.

The public probes force collection with a child realm held only in a parked
stack snapshot. The retaining path traverses the awaited Promise's reaction,
with no continuation-stack root. The child realm also points back to the
awaited Promise. Dropping the Promise and resolver makes this cycle
unreachable and releases the realm and mapping while the result Promise
stays live. Another
probe resumes 32 activations under a different current realm, checks the
33rd call rejects with that wrapper realm's RangeError, and verifies the
resumed traps and restored call budget. ESM linking is exercised with both a
Suspending marker from JS source and a promising export from the linked Wasm
module. The earlier tier-up and suspended-code retirement probes still run.

## Limits and compatibility

An activation reserves 2 MiB of usable address space and one guard page by
default. The Store admits at most 32 simultaneous leases and 64 MiB of usable
stack mappings. Overflow of either budget rejects with a RangeError. Lower
host stack limits and fatal host budget errors retain the runtime's existing
trap policy. No activation slot, mapping or snapshot is allocated before the
first promising call. Instantiating a module with an explicit Suspending
import links its typed adapter and the shared yield tag at that point.

Private native code and per-Store adapter storage are bounded. The caller
pool reuses at most 32 small control instances. Up to 64 import signatures
and 64 export signatures cache adapters subject to the Engine's private
module budget. The Store admits at most 512 Suspending import bindings.
The parked snapshot has at most 16,384 GC values and slot locations per
stack. On x86-64 this is at most 64 KiB of raw GC values and 128 KiB of
slot pointers, before headers. The suspended-byte budget accounts for stack mappings. Native adapter
metadata, snapshots and objects reachable from live frames have separate
lifetimes.

The private adapter ABI currently supports abstract reference and scalar
signatures with at most 32 parameters or results. Concrete-reference
signatures require reproducing the defining module's recursive type graph in
the private bridge and fail cleanly for now. The substrate currently targets
non-ASan x86-64 Unix and Ferroscript's tracing collectors. Building a
private adapter on first use requires an available compiler.

Existing embedding entry points keep their signatures. The JSPI facade adds
no Ferroscript embedding methods. Vendored Wasmtime adds the internal
`OwnedContinuation::ferroscript_js` admission policy, unsafe
`park_roots` and `restore_roots` operations, and typed
`OwnedContinuationLimit` errors. Bootstrapping and ordinary compiler
inlining still use the existing engine paths.

## Public API validation

The final reference is main at `7b1fc4d7`, including shared memories, ESM,
realm retirement, WeakRef and the latest Intl additions. Both release
CLIs used the same profile and harness features with incremental code
generation disabled. The candidate source is `2b92eb5d`.

The hosted WPT run uses the same local `daaca7cb` snapshot, the fixture MIME
map, `--include-esm` and the real realm harness.

| Assertions | Main passed / failed | JSPI passed / failed |
| --- | ---: | ---: |
| Promise integration | 1 / 20 | 21 / 0 |
| Full hosted suite | 1,303 / 22 | 1,323 / 2 |
| ESM | 35 / 0 | 35 / 0 |
| Memory | 72 / 0 | 72 / 0 |

The pass set gained twenty JSPI assertions without losing a pass in any file.
Both full runs had zero pending assertions, setup failures and timeouts.
The two remaining assertions are the pre-existing Module constructor and
instance-prototype IDL parent checks. Three browser-only HTML drivers remain
outside the host's support. The comparison uses the existing expectations.

The Node-backed fixture covers the WebAssembly properties, wrapper arity and
branding, errors, asynchronous ordering, rejection identity, repeated
suspension and 32 independent suspended calls. It passed in eager,
interpreter-only and tiered modes. The fixture checks the native-code marker on
the wrapper's source string. Node includes the numeric function name there,
while Ferroscript uses its existing anonymous NativeFunction form for a
non-identifier name.

### Presence and attribution

The first public namespace metadata added 64 aligned UTF-16 bytes and 24
descriptor bytes ahead of later Core data. Since ordinary property keys
are data offsets, those records renumbered later keys. The first
incremental release comparison on main `73802016` measured −0.535% empty
and +0.129% page. An ablation left the continuation runtime and native API
enabled and removed only the three shell descriptors. Its Core Wasm
matched main byte for byte and its page was −0.524% in 41 pairs. Those
builds also differed in compiled Rust host code, so that comparison alone
cannot assign the full difference to the namespace.

The implementation instead resolves the three keys on the first namespace
read. It publishes their canonical offsets through the existing interner
and retains them in the getter scope. The exhausted name-budget path
loads the full native namespace. The regression enumerates the keys
before loading the native facade, preserves a replacement and deletion,
and repeats with the ordinary name budget exhausted.

The late layout's Core data section is byte-identical to main. A
same-image counter probe enabled or bypassed the three placeholders in
alternating runs. Publishing the names advanced the arena by 64 bytes,
added three entries and left the name table and index in place. The
namespace shell spent an extra 6,118 instructions, of which 3,280 were in
the name-resolution phase. The median encompassing run phase changed by
651 instructions. The probe's own diagnostic host calls are present in
both modes. This bounds the directly observed namespace cost but does not
account for the different host ELF layouts of the original binaries.

In the first non-incremental release pair, also on `73802016`, empty
changed +0.024% and the page −0.049%. After main advanced to `7b1fc4d7`, the matched page again rose by
0.121%, while empty startup was 0.070% lighter.


Exact instruction counts at one-shot breakpoints in those two release
executables put the increase before JavaScript entry. Nine paired runs
spent 1.968 million instructions in closure-binding relocation on main and
2.177 million on the JSPI branch. The following relocation planner executed
the same instruction count. In `Program::bind`, LLVM lowered the same
fallible collection to different iterator loops. The candidate's iterator
path called out per record and started the destination at four entries.

The binder now reserves the validated row count and fills one vector directly,
preserving row order and the existing checked address translation. No
partially bound program escapes a failed translation. The same phase probe
measures 1.300 million instructions in the final build, 0.668 million fewer
than main and 0.877 million fewer than the earlier JSPI build. This recovers
the measured host cost without moving continuation initialization into startup.

Final presence uses non-incremental release builds on core 3, separate 0700
caches, two discarded warming runs and 101 alternating pairs with the default
tier-up threshold. Each invocation ran in an 8 GiB scope. The one-minute load
ranged from 5.17 to 7.02.

| Workload | Main median instructions | JSPI median instructions | Paired change | 95% interval |
| --- | ---: | ---: | ---: | ---: |
| Empty | 21,178,174 | 21,165,795 | −0.0585% | [−0.0621%, −0.0534%] |
| Warm page | 121,323,606 | 120,580,890 | −0.6117% | [−0.6135%, −0.6104%] |

Both satisfy the +0.05% ceiling. The main release SHA-256 is
`88ef01b1531f91521c7a1f4a320c8f4d158c33f9ef296388573209133c7b6f04`.
The candidate release SHA-256 is
`7dc97f8217854d7face4a6b0d94f9adf452f5d7ad1b500cf409450cd85c5c420`.


Separate anonymous-memory runs use eight pairs after discarding the first
pair. These snapshots use the CLI's existing load diagnostics. The instruction
runs above omit the diagnostics.

| Workload at top level | Main anonymous KiB, median [range] | JSPI anonymous KiB, median [range] |
| --- | ---: | ---: |
| Empty | 3,854 [3,848–3,864] | 3,884 [3,876–3,896] |
| Warm page | 16,100 [16,092–16,120] | 16,104 [16,084–16,112] |

### Public call and resident stack costs

The release probes warm the call paths inside the process, then count user
instructions on core 3 in nine alternating pairs of zero- and 2,000-iteration
runs.
The subtraction excludes first compilation and process startup. The
one-minute load ranged from 3.44 to 3.65. All three cases include the same JS
loop and `await`.

| Case | Median instructions/call | Range |
| --- | ---: | ---: |
| Ordinary Wasm and await | 6,000 | 5,994–6,022 |
| Promising, completes without suspending | 17,686 | 17,667–17,690 |
| Promising, suspends once and resumes | 47,289 | 47,285–47,493 |

A completed promising call adds roughly 11,685 instructions over ordinary
Wasm and await. A complete suspension and resumption adds another 29,604.
The probes include typed conversion, stack-root parking and the settlement
job.

Five paired fresh processes per cohort first warm the same 32-slot public
pool, then park zero or 32 activations. Top-level smaps anonymous resident
bytes include the promises, reaction records and touched stack pages. The
median increase for 32 pending calls was 152 KiB at depth zero, 268 KiB at
128 recursive Wasm frames and 404 KiB at depth 384. That is **4.75, 8.38 and
12.63 KiB per activation**, respectively. Single-activation deltas varied
with page placement. The default 2 MiB per activation plus its guard page
is a virtual address reservation.

The raw final receipts are in `target/wasm-jspi-api-bind/`. Main's binaries
and the WPT reference are in `target/wasm-jspi-api-retarget/`. The earlier
ablation and same-image instrumentation are in `target/wasm-jspi-api-layout/`.

### Final checks

| Check | Result |
| --- | --- |
| Node-backed JSPI fixture | Passed in eager, interpreter-only and deterministic tiered modes |
| JS regressions | 901 passed |
| Library | 675 passed, 32 ignored |
| CLI | 28 passed |
| Tier-0 corpus, threshold 2 and encode check | 1,802 passed, 9,616 tier-up compilations, 590 s |
| Tier-0 corpus, threshold inf and encode check | 1,802 passed, zero tier-up compilations, 122 s |
| Agents check | Passed |
| Vendored Wasmtime replay | Fresh archive replay matched all 265 files, including 67 overlay files |
| Hosted WPT with ESM | JSPI 21 / 0 and full suite 1,323 / 2, with no lost passes |
| Performance gate against main | Passed |

The performance gate's largest Zoo score drop was 1.75%. The largest
compile CPU increase was 7.72%. The minimal module and all six Zoo Wasm
outputs were byte-identical. One-minute load was 6.60 at the start and 4.24
at the end.

The Wasmtime replay uses the recorded upstream archive hash. The provenance
merge also restored the already-landed realm-retirement `InstanceId` change
to the patch. The proof of reaction ownership and realm release ran again
after merging WeakRef.
