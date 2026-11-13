# Native primitive operations

Starting point: `98287ce16c5d81d4eaddc4847fcd4d976af58af2`, branch
`agent/native-ops`. Test262-profile builds use `scripts/agent-cargo.sh` in
24 GiB scopes; no Test262 is run. Binaries and uncompressed evidence live in
`target/native-ops`. The baseline binary was built before any source changes.

## Measurement

`bench/generic-loop/generate.py` reconstructs the independent UTF-8 encoder,
scan, fill/checksum and hex loops described in `docs/generic-loop.md`.
Instruction measurements use warm `perf stat -e instructions:u`, N minus 0,
262,144 input UTF-16 units. A fresh mode-0700 cache belongs to each binary,
mode and workload/configuration; the first run is discarded. Commands run in
8 GiB, no-swap systemd scopes with foreground timeouts and logs. Raw rows carry
load averages. Times are secondary and include their accompanying load.

The three startup switches are `FERROSCRIPT_NATIVE_LENGTH=0`,
`FERROSCRIPT_NATIVE_STRING=0`, `FERROSCRIPT_NATIVE_STORE=0`. Their configuration
is part of the disk cache identity; separate directories are still used for
measurements. Default is enabled. Later sections distinguish completed changes
from structural work that remains.

## Step 1: typed-array length

The initial exact ASCII path has 724 instructions. Its 199-instruction typed
length read comprises 6 caller argument/call instructions, 62 split-entry
instructions (frame, receiver casts, imported-call/root protocol), 116 in
`fs_typedarray_length_fast`, and 15 returning the split number. The 116 include
7 entry/context instructions, 2 kind tests, 8 own-map absence checks, 20 direct
prototype checks, 60 shared prototype/accessor/getter checks, 7 buffer-state
checks, 9 width/length instructions and 3 return instructions. These partitions
are derived from a byte-audited native path, not sampled percentages. There is
no Number allocation: the original split ABI already returns `(f64, null)`.

A unit-local combined entry retains successful casts and computes the Number
without an imported helper on the hot path. The existing 32-byte read-site
cell caches a compact receiver shape id, first-prototype identity and watched
epoch. The cold pin validates the original length protector and watches the
direct and shared prototypes. No keys/links can change without invalidating
that epoch; a receiver's own map must keep the recorded shape. Values can
change without an epoch bump, so **every hit still checks the live accessor and
its original getter**. Fixed ordinary buffers retain attached/non-resizable
checks and kind-dependent width. Every miss clears the private cell marker
before the original general path can reuse the cell. No new cache allocation,
GC root, receiver retention or buffer copy is introduced.

Small call-free loops with one comparison-consumed length can also be
versioned. A non-observing preheader probe admits an attached fixed typed view
with the original getter; the fast loop reads an invariant numeric local.
The original loop is the miss arm. The proof rejects receiver writes, other
property reads, stores, arbitrary calls/conversions, opaque instructions,
exceptions and nested loops; its only other allowed call is ToBoolean.
Loop copying is bounded to 100 Wasm instructions, and only accepted loops are
copied. No per-site work is retained beyond the invocation. In particular, the
encoder's potentially replaced `charCodeAt` prevents length hoisting.

First retained result: **724.083 -> 681.987 instructions/ASCII unit** (native,
long N/0 medians). Exact steady backedges are 682, four times after warm-up;
the byte audit identifies 158 instructions for destination length (199 before)
and 50 for string length (51 before). The earlier 157 estimate omitted an
argument move. Mixed native: 898.959 -> 862.115. Short native: 861.692 ->
819.514. Tiered and broad results are recorded below when complete.

Two experiments are retained as evidence, not enabled code: direct combined
validation without the watched site measured 684 instructions/unit; inlining
the entire guarded entry into the encoder measured about 807 and was removed.
Larger live frames and register/root handling outweigh removal of the call.
The desired few-load per-read path is therefore not claimed. It needs a
stronger mutation-invalidated accessor protector or loop specialization that
proves all fallback calls unobservable. The existing watcher intentionally
permits same-shape value changes, so treating its epoch as such a protector
would be incorrect.

`native-ops-length.js`, `generic-loop-lengths.js` and
`typedarray-length-guard.js` match Node in native, deterministic tiered at
threshold 2, and interpreter-only modes. They exercise ordinary receivers,
proxies, subclasses, own/direct/shared prototype overrides, descriptor
restoration, receiver reassignment, detachment, shrinking resizable buffers,
out-of-bounds fixed views, length-tracking views and every element width.

## Step 2: primitive String methods

A smaller cached-cell guard serves only `charCodeAt`, `charAt` and
`codePointAt`. It retains the primitive receiver cast, validates the current
realm's live prototype slot/key and data descriptor in either map layout, and
returns the actual callee before arguments are evaluated. Non-string receivers,
wrappers/subclasses, accessors, absent/moved slots and prototype-chain overrides
retain the original method read. Each intrinsic then checks the captured
callee's built-in code identity. A same-shape function replacement is therefore
observed, including a replacement during argument evaluation: the already
captured function is the one called.

Loop sites use an entry whose name is absent from the runtime manifest, making
it a real unit definition that Cranelift can inline. The original helper name
was matched against the runtime and imported despite its `local` spelling.
Used String intrinsic variants similarly get a unit-local guarded body, with
the original intrinsic variant as the exact fallback. Arithmetic consumers
retain the existing unboxed split-number result; arbitrary-result locals keep
their existing general representation. `codePointAt` now participates in this
same intrinsic mechanism, including surrogate pairing and undefined fallback.
Immutable primitive string lengths also qualify for the small pure-loop probe.
No method result, receiver, flat buffer or descriptor is retained globally.

Exact ASCII path: **682 -> 643 instructions/unit** for this step. Method lookup
falls **105 -> 52**, intrinsic call/result **98 -> 88**. A comparison ceases to
inline and other register/control changes cost 24 instructions, so those
operation savings do not all reach the whole loop. Native scan falls
297.058 -> 217.009; hex 1441.030 -> 1379.086. Short promoted tiered encoder:
829.626 -> 788.600. Long tiered stays interpreted at 5033.8. Mixed native is
**862.115 -> 870.576** (+0.98% for this step); this regression is retained in
the measurements, not hidden by the ASCII win.

The first dictionary-only candidate regressed to 796 instructions because the
actual prototype was compact; byte tracing caught repeated general lookup.
That candidate was corrected before retention. Both map layouts are covered.

The full requested specialization stops at a structural boundary here.
`code` may hold any value returned by a replaced method and is reassigned on
surrogate branches. Keeping it an f64 through all uses requires a guarded
loop/body specialization followed by representation analysis, or general
representation joins; simply declaring the local numeric would be incorrect.
Likewise, the helper convention carries a String receiver, not a caller-owned
resolved flat view. Retaining a resolved byte/UTF-16 view across iterations needs
that convention or loop specialization. Existing rope flattening already runs
once per rope and caches the resulting storage; the per-call representation
check/load remains. No eager flattening, widened copy or new persistent cache
was introduced as a shortcut.

The String regression and the existing split-intrinsic regression match Node
in native, threshold-2 deterministic tiered, and interpreter-only modes. Cases
include ropes, narrow/wide slices, surrogate pairs/unpaired units, negative,
fractional, NaN and infinite positions, method replacement/getters, arbitrary
result kinds, wrappers/subclasses/proxies and callee/argument/coercion order.

## Step 3: Uint8 stores

The original ASCII store's 122 instructions are 8 caller/indirect-call setup
instructions and 114 in the general numeric-index helper. The helper includes
its large frame, retained receiver/typed-record casts, kind dispatch, Number
recognition and immediate decoding, an exact i32 index round trip, owner/storage
dispatch, one range check, clamping/ToUint8 dispatch and conversion, the store,
and frame restoration. No allocation is reached in that ASCII path.

Loop calls can now use a unit-visible Uint8 guard with the same evaluated
arguments and original store as its miss. Successful casts are retained. The
index round trip and element range test each run once on a successful store.
The byte kind is checked once. A small immediate Number supplies its integer
bits directly; another finite Number below 2^63 truncates in Wasm and keeps the
low byte. Larger magnitudes, NaN/infinity, non-Numbers and other view kinds use
the original store, preserving conversion-before-index-validation, errors and
resize/detach during value conversion. Both GC bytes and large linear buffers
have direct stores. Shared, external, resizable, tracking and detached storage
retain their original paths. The optimization adds no allocation, data copy,
cache or persistent root.

The first all-loop selector regressed native Navier–Stokes by 5.44% by putting
an extra typed-array test before every ordinary array store. Keeping the
existing dense numeric/boxed Array predicates ahead of that guard removed most
of it; a native +0.105% remained. The retained profitability selector restricts
this route to functions that read a length. Fixed-bound array kernels keep their
original code. This selector proves profitability only; all type/storage/value
guards and general fallbacks remain mandatory. It accepts the encoder and fill.

The initial store candidate measured 605 ASCII instructions, the ordinary-array
refinement 610. Final review additionally binds length-site proofs to the pinned
intrinsic identity and caches its slot in the same cell. Realm reference globals
can switch independently of the agent-wide watcher epoch, so checking only the
direct prototype identity was insufficient. The cell now uses six scalar words:
intrinsic identity, accessor slot, receiver shape, direct-prototype identity,
epoch and marker. Its private hints are cleared only when invalidating that
marker; ordinary general-read cache entries are preserved. No additional roots
or cell capacity are used. This adds three steady instructions versus the
initial length implementation.

The reviewed path is **613** instructions/ASCII unit, byte-audited over four
steady backedges. Destination length is now **161**, String method lookup
**52**, intrinsic call/result **88**, and the byte store **91**. Primitive String
length is 50; all other comparison/control/update work is 171. These disjoint
parts sum to 613. The original corresponding parts sum to 724.

Kind dispatch is still per access. Hoisting it, reusing integer/range facts
across accesses and retaining the view's resolved storage through callbacks
requires guarded loop versioning/representation facts. This structural portion
is not claimed complete. No buffer pointer or live length is cached through an
unknown call. The per-access fallback remains correct when a call can mutate
prototypes, resize/detach a buffer or reassign a variable.

`native-ops-store.js` matches Node in all three modes. It covers small/large
buffers and offset views, numeric conversions including NaN/negative/huge
values, invalid indices with observable conversions and BigInt/Symbol errors,
resize/detach during conversion, tracking/out-of-bounds views, subclasses,
shadowed length, ignored numeric prototype setters, other element kinds,
ordinary Arrays/objects/setters, proxies, shared storage and DataViews. A WAT
coverage check confirms boxed, numeric and invalid-index functions actually
call the new unit store entries. Complete UTF-8 byte/progress validation also
matches Node (118 cases per mode).

### Final flat UTF-16 refinement and upstream integration

The required merge is `624c0c9e`, bringing in `9921b89b`'s shared text codec.
Its fixed inclusion cost is reported separately where applicable. A later
instruction audit found the reason for step 2's mixed-input regression: the
unit intrinsic imported `fs_string_code` for an already flat StringChars array.
It now reads packed UTF-16 directly, with the same offset/bounds semantics and
the existing rope fallback. The runtime's other intrinsic bodies are unchanged.
This removes a recurring cross-instance call without a new representation or
copy. Initial merged measurements: native ASCII 611.086, mixed 764.319, short
ASCII 689.458 instructions/unit; all focused three-mode regressions pass.
Final tables below use the integrated source and repeat the measurements.

## Final integrated measurements

These tables compare the preserved binary from `98287ce1` with runtime source
`5d2a4a28`, after the required upstream merge. See
[provenance](native-ops/provenance.json) for binary hashes and input hashes.
The final exact path has intervals **3763, 811, 611, 611, 611, 611**; each of the
last 611 instructions was checked against cached ELF machine bytes.

| Native steady operation, including setup/result moves | Before | Final |
| --- | ---: | ---: |
| `text.length` | 51 | 50 |
| `destination.length` | 199 | 161 |
| `charCodeAt` method lookup | 105 | 52 |
| `charCodeAt` intrinsic and result | 98 | 86 |
| Uint8 element store | 122 | 91 |
| Remaining comparisons/control/updates | 149 | 171 |
| **ASCII encoder** | **724** | **611** |

The original store's 122 instructions partition into caller setup (8), helper
entry/exit and saved locals (26), receiver/record casts (23), kind tests (5),
buffer/storage checks (19), integer-index conversion/checks (9), range test (2),
Number decoding plus ToUint8 conversion (23), and address/store (7). This is a
disjoint partition of the audited path. The final helper has 85 instructions,
plus 6 caller instructions. The String intrinsic still returns an immediate
Number to the encoder's general `code` local; it allocates no heap Number.
The unboxed split result is used where the existing arithmetic lowering permits
it. Removing that remaining tagged representation is part of the structural
work described above.

The wide-character refinement changes inlining decisions: the final ASCII scan
is 234 instructions/unit, versus 217 for the smaller intermediate String body.
Both improve on baseline 298. Cranelift's current module inlining budget uses
IR value count, not Wasm bytes; extending a helper can move its caller across
that threshold. The final body is retained for its much larger mixed-encoder
saving and the measured broad results below. No compiler/inliner thresholds
were changed.

### Same-binary cumulative A/B

The final executable, current safety checks and current runtime are identical
in this experiment. Masks 0/1/3/7 mean all switches off, length, length+String,
and all three. Each mask has its own cache. Two recorded N/0 repetitions follow
a discarded warm-up. This separates the operations from the upstream codec's
fixed inclusion cost. Differences from the historical 682/643/613 series above
include the final length safety checks and the final wide-String refinement;
code layout also depends on which helpers are present.

| Mask | Native long ASCII | Native short ASCII | Tiered long ASCII | Tiered short ASCII |
| --- | ---: | ---: | ---: | ---: |
| 0 | 724.083 | 861.648 | 5033.840 | 871.073 |
| 1 | 685.080 | 822.653 | 5033.843 | 832.394 |
| 3 | 644.093 | 781.563 | 5033.814 | 790.257 |
| 7 | 611.056 | 689.426 | 5033.867 | 700.666 |

### Encoder and neighboring loops

Three final repetitions, median warm N minus median warm 0, per UTF-16 unit.
Baseline focused cases have two repetitions; mixed short has three.
The one-call tiered cases stay interpreted; repeated short calls promote.

| Loop | Native before | Native final | Change | Tiered before | Tiered final | Change |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| encode-ascii-long.n.js | 724.083 | 611.074 | -15.61% | 5033.796 | 5033.853 | +0.00% |
| encode-ascii-short.n.js | 861.692 | 689.430 | -19.99% | 871.129 | 700.682 | -19.57% |
| encode-mixed-long.n.js | 898.959 | 764.338 | -14.98% | 6143.989 | 6143.966 | -0.00% |
| encode-mixed-short.n.js | 1072.439 | 843.920 | -21.31% | 1090.455 | 864.018 | -20.77% |
| fill-ascii-long.n.js | 488.012 | 426.072 | -12.69% | 1575.307 | 1575.274 | -0.00% |
| hex-ascii-long.n.js | 1441.093 | 1377.070 | -4.44% | 5245.455 | 5245.397 | -0.00% |
| scan-ascii-long.n.js | 298.056 | 234.035 | -21.48% | 1714.351 | 1714.353 | +0.00% |

The isolated pure length-count loop falls **224.957 → 13.994** native
instructions/iteration. Its long tiered call remains interpreted
(879.062 → 879.076). The preheader probe is deliberately narrower than a
general encoder loop, so this is evidence for hoisting only when its proof
applies.

### Supplied workloads and page

One recorded N/0 pair per workload/mode after individual discarded warm-ups.
All 26 nonzero workload digests match baseline. These counts, rather than
shared-host timings embedded in BENCH stdout, are the comparison.

| Workload | Native instruction change | Tiered instruction change |
| --- | ---: | ---: |
| app-classes | -0.129% | -0.119% |
| app-functional | -0.798% | -0.618% |
| app-json | +0.016% | -0.106% |
| app-mapset | -0.171% | -0.155% |
| app-objects | -0.140% | -0.158% |
| app-text | -1.912% | -1.591% |
| app-vdom | -0.439% | -0.350% |
| tooling-acorn | -1.185% | -0.938% |
| tooling-prettier | -0.412% | -0.164% |
| zoo-deltablue | -0.080% | -0.025% |
| zoo-navier-stokes | +0.001% | +0.001% |
| zoo-raytrace | +0.026% | -0.006% |
| zoo-richards | -0.000% | +0.000% |
| **Geometric mean, 13** | **-0.403%** | **-0.326%** |

Five alternating page repetitions, median total warm instructions (no N/0
subtraction), repeat the initially observed small fixed-loading change:

| Page mode | Baseline | Final | Change |
| --- | ---: | ---: | ---: |
| native | 290,180,256 | 290,469,470 | +0.100% |
| tiered | 155,426,160 | 155,649,646 | +0.144% |

Both page modes satisfy the **0.3%** limit. Output matches baseline. The
required upstream codec merge is included in this final comparison.

The complete 13-workload selections also ran after each step. Before upstream
integration, the native/tiered geometric changes versus baseline were length
−0.009%/−0.008%, String −0.372%/−0.302%, and reviewed stores
−0.399%/−0.327%. Their corresponding page changes were
+0.009%/−0.019%, +0.011%/−0.032%, and +0.016%/−0.012%.
Full rows, including each zero control, are archived rather than inferred from
the final run.

### Portable/native code size and memory

Canonical artifacts count the shared runtime and unit once, excluding name/
content aliases and tier-0 shell/entry caches. Native `.text` is read from the
cached ELF section table; `.cwasm` includes metadata and other sections.
The encoder's portable unit grows **16,566 → 18,864 bytes (+13.87%)**; the
combined deployed runtime+unit grows **1.011% portable, 0.951% native artifact,
0.935% native `.text`**. Across the 13 workloads the largest combined increases
are **0.975%, 0.966%, 0.969%**, respectively. Page increases are
**0.117%, 0.143%, 0.143%**. All combined outputs satisfy 2%.

For the encoder the runtime's native `.text` is 8,290,304 → 8,364,032 bytes,
and the unit's is 32,768 → 36,864. The upstream codec accounts for much of that
fixed runtime inclusion: its own documented increment is 13,224 portable bytes
and 65,536 native `.text` bytes. In the final binary's switch A/B, runtime
`.text` grows 8,355,840 → 8,364,032 and unit `.text` 32,768 → 36,864.
These are code footprints, not a claim that every mapped code page is resident.
[Artifact sizes](native-ops/artifact-sizes.json) and
[same-binary sizes](native-ops/ab-artifact-sizes.json) retain all components.

Warm native CLI peak RSS, medians of three processes including loading, is
**24.56 → 25.62 MiB** for ASCII long and **25.41 → 26.22 MiB** for mixed long.
The zero-call controls also rise: 24.39 → 25.28 and 24.99 → 25.63 MiB.
The raw rows include load averages. These are fixed loading/noise differences,
not evidence of lower resident memory or per-character savings.

Separate native GC diagnostics report zero collections and **16 MiB reserved**
for ASCII long and short, before and after. Long N and 0 have the same GC
occupancy within each binary (about 0.71 MiB baseline, 0.72 MiB final), with
4 KiB more resident GC storage in the integrated binary. The shared exported
linear memory is 1.44 MiB reserved for the long driver and 0.30 → 0.55 MiB
resident from 0 to N, identically before/after; runtime and program exports
alias the same memory and must not be added. Short-call allocation is unchanged
within diagnostic rounding: the existing result objects are still per call.
No per-character allocation or collection is removed because none existed in
the original native ASCII path. New guards/casts introduce no copied payload,
new receiver/string/buffer roots beyond the invocation, or unbounded cache.
The existing site remains 32 bytes; the loop-copy limit remains 100 instructions;
used helper bodies are deduplicated per variant per unit. Compiler temporary
AST/local storage is released with the compilation and measured separately.

### Compilation

Three retained frontend compilations per binary/case follow a discarded
warm-up. `compile --link runtime` uses a warm shared runtime, regenerates and
validates portable unit Wasm, and excludes Cranelift. Its instruction increases
are 2.122–3.934% across the supplied page/workloads, 6.065% for the small encoder.

| Frontend case | Before (G instructions) | Final (G) | Change | Unit Wasm bytes before → final |
| --- | ---: | ---: | ---: | ---: |
| page.js | 67.9953 | 69.4382 | +2.122% | 14,657,511 → 14,661,515 |
| app-classes.n.js | 0.4465 | 0.4602 | +3.073% | 111,007 → 112,236 |
| app-functional.n.js | 0.3880 | 0.3992 | +2.873% | 87,587 → 88,820 |
| app-json.n.js | 0.2594 | 0.2680 | +3.292% | 63,031 → 64,337 |
| app-mapset.n.js | 0.3708 | 0.3833 | +3.354% | 79,751 → 81,489 |
| app-objects.n.js | 0.2664 | 0.2756 | +3.437% | 60,417 → 61,631 |
| app-text.n.js | 0.3178 | 0.3303 | +3.934% | 71,808 → 73,838 |
| app-vdom.n.js | 0.4586 | 0.4761 | +3.832% | 108,971 → 111,553 |
| tooling-acorn.n.js | 2.0753 | 2.1359 | +2.922% | 1,121,196 → 1,126,332 |
| tooling-prettier.n.js | 11.0774 | 11.3829 | +2.758% | 2,878,811 → 2,885,386 |
| zoo-deltablue.n.js | 0.4557 | 0.4697 | +3.075% | 113,247 → 114,385 |
| zoo-navier-stokes.n.js | 0.4000 | 0.4104 | +2.589% | 91,736 → 92,198 |
| zoo-raytrace.n.js | 0.5594 | 0.5731 | +2.457% | 157,356 → 157,908 |
| zoo-richards.n.js | 0.3622 | 0.3719 | +2.686% | 91,503 → 91,971 |
| encode-ascii-long.n.js | 0.1215 | 0.1288 | +6.065% | 16,566 → 18,864 |

An alternating repeat confirms frontend instruction changes for encoder,
Acorn and page at +6.10%, +3.05% and +2.22%. Their median CPU times
(user+system) are 0.0470 → 0.0430 s, 0.3290 → 0.3425 s, and
10.281 → 8.482 s, with 1-minute load ranges 32.92, 31.08, and
35.59–46.92 respectively. Load and short timings are too noisy for speedup
claims; the archive includes every sample, wall/CPU time and peak compile RSS.
Native unit compilation is measured separately below.

For the native check, `native_compile.py` uses the zero-call drivers (same
function bodies) and the page, copies the binary/configuration’s warm runtime
cache into an isolated compilation cache, and removes **only program-unit**
artifacts before each cold run. Subtracting its following warm run isolates
frontend + unit Cranelift + native-artifact serialization, without timed
runtime compilation. Three alternating retained repetitions follow a discarded
warm-up. The table reports median instruction differences and the fastest
CPU difference, following the gate’s noise-resistant convention. Times include
the corresponding 1-minute cold-run load; full cold/warm load averages and
wall times remain in the rows.

| Native unit compilation | Before → final (G instructions) | Change | Fastest CPU seconds before → final | Load before / final |
| --- | ---: | ---: | ---: | ---: |
| page.js | 414.221 → 415.903 | +0.406% | 39.1170 → 42.0018 | 14.38 / 19.96 |
| app-classes.0.js | 2.879 → 2.914 | +1.210% | 0.2377 → 0.2396 | 22.54 / 22.54 |
| app-functional.0.js | 1.933 → 1.966 | +1.712% | 0.1654 → 0.1704 | 22.54 / 22.54 |
| app-json.0.js | 1.369 → 1.399 | +2.189% | 0.1153 → 0.1168 | 22.54 / 22.54 |
| app-mapset.0.js | 1.706 → 1.739 | +1.924% | 0.1439 → 0.1473 | 19.38 / 19.38 |
| app-objects.0.js | 1.327 → 1.358 | +2.374% | 0.1106 → 0.1151 | 24.24 / 24.24 |
| app-text.0.js | 1.456 → 1.523 | +4.581% | 0.1193 → 0.1279 | 20.90 / 20.90 |
| app-vdom.0.js | 2.642 → 2.708 | +2.489% | 0.2197 → 0.2194 | 20.90 / 20.90 |
| tooling-acorn.0.js | 14.485 → 14.592 | +0.738% | 1.1003 → 1.1059 | 16.71 / 17.99 |
| tooling-prettier.0.js | 75.041 → 75.644 | +0.804% | 6.0213 → 6.0423 | 8.68 / 13.38 |
| zoo-deltablue.0.js | 2.958 → 2.985 | +0.913% | 0.2510 → 0.2784 | 7.90 / 7.90 |
| zoo-navier-stokes.0.js | 2.314 → 2.327 | +0.568% | 0.2340 → 0.2421 | 7.90 / 7.90 |
| zoo-raytrace.0.js | 4.170 → 4.187 | +0.399% | 0.3251 → 0.3279 | 8.06 / 8.06 |
| zoo-richards.0.js | 2.324 → 2.336 | +0.479% | 0.1922 → 0.1910 | 8.06 / 8.06 |
| encode-ascii-long.0.js | 0.315 → 0.357 | +13.332% | 0.0338 → 0.0376 | 29.43 / 29.43 |

The maximum instruction increase is 13.332% on the small encoder; the
maximum fastest-CPU increase is 11.44%, also on the encoder. The workload/page
instruction range is +0.399–4.581%. These measured compilation checks remain
within 15%; they do not claim stable wall-time speedups on this shared host.
Warm CLI RSS, frontend compile RSS, and cold native compilation RSS are separate
measurements; none is presented as the collector’s live-data size.

## Verification and handoff

- Final runtime source: all three new operation regressions match the exact
  Node-produced stdout in native, deterministic threshold-2 tiered, and
  threshold-inf interpreter-only modes (**9/9**). Repeating with all three
  switches off also passes **9/9**. Earlier per-step focused checks include
  the existing length-guard, generic-loop-length and split-intrinsic cases.
- Independent complete UTF-8 byte/progress validation matches Node for
  **118 cases × 3 modes = 354**, including malformed surrogate cases and small
  destinations. Every final focused benchmark exits successfully.
- `FERROSCRIPT_JS_VARIANTS=default,unoptimized scripts/agent-cargo.sh test
  --test js_regressions`: **1,530 passed, zero failed**, after the upstream
  merge and final UTF-16 refinement. Build/test memory limits are 24 GiB;
  only one build/test ran at a time.
- The Node 24.16.0 executable specified in the task produced all three new
  `.stdout` files; rerunning Node and `cmp` confirms them.
- `python3 scripts/agents.py check --path .`, Python benchmark compilation,
  and `git diff --check` pass. No Test262 was run. No tier-0 source, protected
  runner/gate/ledger or agent script was edited; no stash or push was used.
- The required `git fetch origin && git merge origin/main` completed cleanly
  as `624c0c9e`, integrating upstream `9921b89b`. No other branch was merged.

The contained fast paths are complete. The original ambitious endpoint remains
structural: a stronger mutation-invalidated typed-length getter protector for
a few-load general read; guarded loop representation joins to retain arbitrary
method results numerically; a caller-owned resolved String view; and loop
versioning/range facts to hoist the store kind and reuse resolved storage.
Unknown callbacks, prototype changes, buffer mutation and receiver reassignment
must retain the general arms. This round does not bypass those effects.

### Reproduction and evidence

`bench/native-ops/measure.py` takes `--binary`, `--label`, `--out`,
`--modes native,tiered`, `--reps`, and input paths. Reconstruct the family with
`python3 bench/generic-loop/generate.py`, and the pure length probe with
`python3 bench/native-ops/generate.py`. Native is `ferroscript run FILE`;
tiered adds `FERROSCRIPT_TIER_DETERMINISTIC=1` and `--tiered` with its default
threshold. The focused semantic runner supplies threshold 2 or inf explicitly.

Run benchmark scripts in the task's 8 GiB/no-swap scope with a foreground
`timeout`; run builds/tests using `scripts/agent-cargo.sh` in a 24 GiB scope.
Give another executable/configuration a new label/cache. `ab.py`, `page.py`,
`compile.py`, `native_compile.py`, `artifacts.py`, `gc.py`, `check.py` and
`trace.py` expose the individual experiments. `summarize.py --input
 docs/native-ops --out target/native-ops/reproduced-results.json` reads either
plain target rows or their committed `.gz` archives and reproduces
[results.json](native-ops/results.json). Native artifacts/binaries and full
ptrace JSON stay in `target/native-ops`; audited executed paths, all retained
measurement rows, build/check logs and binary/input hashes are archived under
[docs/native-ops](native-ops/). Historical rejected candidates are identified
in the text and kept as evidence, not mixed into final medians.
