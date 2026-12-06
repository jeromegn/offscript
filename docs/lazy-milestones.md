# Equivalent-program milestone measurements

`scripts/lazy-milestones.py` is an independent research harness for comparing
classic JavaScript programs in release Offscript eager/lazy and standard
native QuickJS-ng 0.16.2. It does not modify a gate, existing benchmark runner,
adapter, pin or ledger. Measurement results belong in a new external evidence
directory; existing evidence is never overwritten.

The harness implements source freezing, launch/exec clocks, streamed markers,
output checks, cache-state preparation and native-hit requirements. Functional
flush and equivalent-output checks passed for accepted release Offscript and
pinned QuickJS-ng; normal comparisons are still pending. No performance
improvement is claimed by the harness implementation itself.

## Identical programs

`freeze` verifies the preserved input manifest and creates immutable scripts:

- Acorn **8.19.0** parses jQuery **3.7.1**, with locations, ranges, tokens and
  comments. There is one first parse and three subsequent parses. The first
  result marker reports token/comment counts before the AST digest walk;
  `first_verified` reports the structural AST/token checksum. Later work includes three
  parses and final verification. First and final digests must match.
  This checksum omits AST location objects and comment text; enabling the parser's
  location/range/comment options is not an exhaustive equality check of those fields.
- Network and 2.6 MB YouTube base scripts use the exact frozen inert DOM shim.
  Their result is a public capability check after top-level initialization.
  These are **startup-only** workloads: no layout, network, video playback or
  invented sustained work. They have no `later_batch` marker.
- `zero-request-control` contains an unused function and inline print markers.
  It isolates startup/descriptor costs with no native batch request and is
  explicitly a control, not a successful target-program optimization.

All engines receive the same script bytes, fixed iteration count, marker
statements and digest checks. There are no iteration environment variables or
engine-specific JavaScript branches. The frozen Acorn assembly comes from the
preserved manifest, whose source literally identifies 8.19.0; an older verbal
description of 8.15.0 must not be used for these inputs. Libraries and input
text are neither downloaded nor patched by this harness.

## Three clocks and buffering

The controller records monotonic time immediately before `Popen`. This includes
the common perf/rsswrap/taskset launch chain. A separate common helper,
`bench/milestones/exec-stamp.c`, writes a monotonic timestamp and PID through an
inherited pipe immediately before `execve` of the engine. Its boundary includes
the short pipe write/close, exec, dynamic loader, engine initialization, source
compilation or native cache loading, and execution. It excludes perf setup.
Both clocks are reported; neither is called the exact first CPU instruction.

Each milestone's external clock is the controller's stdout receipt. Receipt is
an upper bound on emission, with scheduling, pipe and reader delay. The runner
records an interval from its most recent empty-pipe observation to receipt,
polling at 5 ms. Coalesced markers share a receipt and must not be assigned
fabricated submillisecond separation. Internal `Date.now` offsets start after
the first inline print and report work within the program, at millisecond
granularity; they cannot measure pre-entry compilation.

Both hosts explicitly flush print: Offscript `guest_print` writes and flushes
stdout, and the pinned QuickJS-ng `js_print` calls `fflush(stdout)`. A separate
functional probe prints, performs 250 ms of Date-based work, then prints again.
It requires separated receipts and verifies that the exec-timestamp FD survives
the common launcher. Probe elapsed values are buffering checks, not benchmark
results. No PTY, preload, `std.out.flush`, or engine-specific program work is
added. The new C source is built and hashed outside a benchmark window; the
existing `bench/rsswrap.c` and its binary remain untouched.

## Program/resource measurements

The controller enters one bounded memory scope before measured trials, avoiding
a systemd RPC on every launch. Per-trial commands use the same perf, hashed
existing rsswrap, taskset and exec-stamp helper for both engines. Whole-chain
user instructions/cycles include the small common launcher/helper work; no
empty-program subtraction is silently applied. Child user/system CPU and
kernel HWM come from rsswrap, avoiding Python's inherited RSS floor. Program
done and observed chain exit are separate markers.

Normal measurements use `OFFSCRIPT_TIMINGS=0`, `LOAD_TIMINGS=1` and
`LAZY_STATS=1`. TIMINGS diagnostics require separate evidence and their RSS
must not enter normal memory comparisons. The runner records logical cache
contents and allocated file blocks, including aliases; these do not establish
physical write traffic, unique disk extents or guest live heap.

## Cache and source provenance

Each executable/mode/case has private caches. The states are:

- `all_empty`: no runtime, source/top-unit or native-batch application cache.
- `runtime_only`: copy only verified `runtime-*` artifacts from a separate
  warm.js seed; source/top units and lazy/native bodies remain absent. Optional
  engine runtimes not used by warm.js can remain cold.
- `learned`: record a separate full workload population, then use fresh
  processes. Lazy trials require the same native batch sequence, successful
  native hits, zero compiler attempts and top-unit cache mapping. Actual batch
  request traces must reconcile with hit/miss statistics; all three target
  programs require positive native-request coverage. Only the named zero-request
  control permits zero. A populated
  cache directory or rounded compile=0 is insufficient proof.

QuickJS-ng parses/compiles source in each new process; no persistent process
cache or compiled bytecode is assumed. A future bytecode variant would be a
separate named configuration with preparation costs. OS caches are never
globally flushed, so application-cache states are not called cold disk.

Engine manifests require binary SHA256, source identity and build provenance.
QuickJS-ng must identify version 0.16.2 and standard unpatched sources, rather
than Bowser's patched engine. Configured batch sizes are explicit engine
metadata, become part of the configuration identity, and are never selected
through inherited shell flags. Other Offscript codegen flags and preload
settings are cleared. Normal trials require at least three repetitions and
rotate engine order. Output digests, milestone value/order, and unmarked output
must match across engines. Markers' clocks are excluded from semantic equality.

Bounded batch-size screening can use `--exploratory --reps 1`; the plan and
summary label it a single observation, not a repeated median. This does not
change the normal minimum of three interleaved repetitions. Screen source-cold
`runtime_only` costs before committing to full repeated cold comparisons of
every suboptimal configuration; repeat the selected configuration normally.

## Invocation

Prepare immutable inputs without running an engine:

```sh
python3 scripts/lazy-milestones.py freeze --output /absolute/new-inputs
```

An engine manifest contains an `engines` array. Each entry has `name`, `kind`
(`offscript` or `quickjs-ng`), `binary`, `sha256`, `source_commit`, `build`, and
empty `flags` (extra preloads/codegen substitutions are rejected). `build` is
an object with a provenance JSON path. Offscript additionally requires
`build.profile: "release"` and matching release/profile/hash attestation.
Offscript entries have `mode` (`eager` or `lazy`) and an
optional explicit `batch_bytes`. QuickJS-ng entries additionally have
`version: "0.16.2"` and `standard_unpatched: true`. It is launched with
`--script`. Engine names and paths are recorded in every result.

A lazy configuration can explicitly set `lazy_tier` to `quick` or `full`.
Other values, eager-tier fields and non-Offscript tier fields are rejected. The
selected tier becomes only that process's `OFFSCRIPT_LAZY_TIER`; inherited
Offscript flags are still cleared. Omitted tier retains the original default
quick baseline. Full tier requires its own named configuration, private cache,
population, functional/flush proof and successful learned-native proof. Full
compilation cost must not be hidden inside a quick-tier or cold-source claim.

```sh
# Root freezes this helper and records compiler flags/version and source hash.
cc -O2 -Wall -Wextra -Werror -std=c11 -o /toolchain/exec-stamp \
  bench/milestones/exec-stamp.c

# Functional setup only; run before a quiet benchmark window, never during it.
python3 scripts/lazy-milestones.py probe --engines /evidence/engines.json \
  --exec-stamp /toolchain/exec-stamp --exec-stamp-sha256 SHA256 \
  --output /evidence/new-functional-probe

python3 scripts/lazy-milestones.py verify --engines /evidence/engines.json \
  --inputs /absolute/new-inputs/manifest.json \
  --cases zero-request-control network base acorn-jquery \
  --exec-stamp /toolchain/exec-stamp --exec-stamp-sha256 SHA256 \
  --output /evidence/new-functional-programs

# Default action prints a plan; --execute needs a root-coordinated quiet window.
python3 scripts/lazy-milestones.py run --engines /evidence/engines.json \
  --inputs /absolute/new-inputs/manifest.json --states learned --reps 3 \
  --cases zero-request-control network base acorn-jquery \
  --exec-stamp /toolchain/exec-stamp --exec-stamp-sha256 SHA256 \
  --flush-proof /evidence/new-functional-probe/flush-proof.json \
  --functional-proof /evidence/new-functional-programs/functional-proof.json \
  --output /evidence/new-measurements --execute
```

The default evidence input origin is the preserved native-cache input manifest
under `/data/ferro-agents/lazy-native-cache-20261031/harness/`. The new source
manifest records its hash, every source hash and the assembler hash. Measured
sample JSON retains exact commands, clocks/intervals, output, native proof,
resource limits and cache footprint. A failed equality or pure-hit condition
stops the run while preserving raw evidence. No measurement should be claimed
until functional checks and independent review have completed.

The execution monitor uses a bounded timeout/kill/reap path even if a child
closes stdout/stderr early. A separate one-second post-kill drain deadline and
checks inside reads prevent inherited pipes or continuous output from starving
the deadline. Malformed markers and read errors preserve raw and
JSON evidence before rejection. `scripts/lazy-milestones-check.py` exercises
these paths with fake functional children, plus missing counters, request/event
mismatches and the explicit zero control; it runs no engine or benchmark.

Initial functional evidence is under
`/data/ferro-agents/lazy-advantage-20261031/milestones/`: `functional-probe-v2`,
`functional-programs-v2`, and `failure-checks-v1`. The failed
`functional-programs-v1` is retained: strict cache proof caught an initial
runtime-seed directory-permission error. The seed helper now preserves 0700
directories/0600 files and verifies copied hashes. No timed result used that
failed setup. Source inputs v1/v2 have identical program bytes; v2 explicitly
records positive/zero native-request expectations and pending flush verification
as source metadata. A normal plan links actual functional/flush proof hashes.

Learned eager visits require a program-native loading phase and absence of the
source-compiler phase on the supported builds. Functional verification runs a
second eager process as well as a second lazy process. QuickJS rows explicitly
record `source-per-process`, even in a learned-Offscript comparison.

The initial functional/fault artifacts came from intermediate controller
snapshots; exact SHA-matched copies are preserved under the evidence
`milestones/provenance/` directory. Later changes added proof gating, summaries
and bounded-drain/eager-hit verification. Fresh final-source proof is required
before normal measurements; earlier proof is not relabeled as testing a later
monitor.

## V3 browser fixture normalization

An unmeasured CPU0 probe established that stock QuickJS-ng0.16.2's global
`navigator` is configurable/enumerable but non-writable. The original shim's
`var navigator = ...` assignment is ignored there. Offscript's script var binding
is non-configurable/enumerable/writable and receives the fixture. A descriptor
inventory of all95 promised fixture globals found only `navigator` non-writable
in QJS and none in Offscript. The v2 browser/QJS results are consequently
provisional; they remain immutable, while same-host eager/lazy comparisons are
unaffected. Executed Acorn code does not reference navigator and jQuery remains
an input string, not executed code.

`freeze --host-normalization` makes a distinct v3 input set. Before the shim,
the same JavaScript defines all95 fixture globals as writable/enumerable data
properties with `configurable:false`. GlobalDeclarationInstantiation has
already installed script var/function bindings, so requesting configurable:true
would be wrong on Offscript. The initializer then replaces the QJS navigator value
normally. The declared-global list and expected types/function arities come
from pinned Acorn8.19.0 parsing the hash-verified shim source.

Each browser program checks all95 global data descriptors/types/arities and32
primitive/identity conditions, including exact user agent/platform, dimensions,
window aliases, navigator identity, storage identity and prototype aliases. Its
compact `FIXTURE` line is3359bytes, below PIPE_BUF, and `host_ready` separates
normalization/shim/assertion work from library initialization. The same source
runs on every engine; no engine-name branch is added.

An additional unmeasured audit compares the complete own-enumerable fixture
value graph, function arity/prototypes and cross-global aliases in every
configuration. This deliberately materializes unused function prototypes only
in the audit, not in the timed program. It is not an exhaustive proof of all
ambient host features or language semantics. `verify` records its source/hash
and per-engine matching graph fingerprints; normal runs require that proof.
The initial eager/QJS CPU0 audit outputs matched byte-for-byte at71672bytes.

V3 changes only network/base program bytes. Acorn and the zero-request control
are byte-identical to v2. No v2 source/result/report hash is rewritten; a new
qualification note accompanies the old rows. Do not attribute v2→v3 timing
changes solely to the runtime, since v3 adds explicit common setup work.
Evidence: `milestones/navigator-probe-v1` and `fixture-audit-v3` under the external
evidence root, including raw descriptors, normalization checks and graph output.

## Explicit bootstrap tier and supplementary classic bytecode

An optional `bootstrap_tier` engine field accepts only `full` or `quick` on a
named Offscript lazy configuration. It sets `OFFSCRIPT_LAZY_BOOTSTRAP_TIER` after
clearing inherited Offscript controls. This selects initial compilation and
is independent of `lazy_tier`, which selects deferred batch compilation. Missing
fields preserve engine defaults; different configurations have separate runtime
seeds, populations and functional proofs. An old binary that ignores a new flag
does not establish validation of that tier; use its attested supporting release.

The supplementary `quickjs-classic` kind accepts only `mode:source` or
`mode:bytecode`, pinned standard QuickJS-ng0.16.2, the reviewed helper build seal
and empty extra arguments. `classic_controller` contains the metadata validator
`path` and SHA256. Bytecode mode also requires an `artifacts` mapping from exact
original source filename to artifact-manifest `path` and SHA256. These are
explicit known artifacts, so this configuration is allowed only in a learned
matrix. Preparation remains a separate measured cost; it is never performed
inside the runner or silently charged to another row.

Before the launch clock, the reviewed metadata validator checks build/core and
library identities, private artifact permissions, exact original filename/source
identity, complete artifact/payload SHA, bounded format and preparation manifest.
The controller reconstructs the direct helper argv and rejects disagreement
with the sealed commands. Every row inherits the same recorded working directory;
launch from the prepared artifacts' common cwd rather than weakening that check.
The measured path is still the same perf/rsswrap/taskset/exec-stamp chain, with
no additional Python process. A known artifact load does not reopen source;
this distribution policy differs from Offscript's source-keyed CLI cache and is
reported explicitly. Immutable input/source checks still occur outside clocks.

Every helper row must emit exactly one matching `QJS_CLASSIC` proof. Source mode
reports one top-level source compile; bytecode mode reports zero, matching build,
filename, source and payload size. Guest success, milestones, digest and fixture
graph remain independently required. Ordinary dynamic eval is included in
program work; the counter concerns top-level compilation only. Stock QJS rows
retain `--script`, which forces classic execution. The pinned detector otherwise
accepts ordinary scripts as modules; default raw-file invocation is not the
parity comparator.

`probe --probe-input /absolute/frozen/flush-probe.js` accepts only the exact
existing common print/busy-loop/print bytes, allowing a sealed bytecode artifact
to establish actual bytecode-mode flush behavior. Without the option, the
existing probe generation is unchanged. The bytecode configuration must include
artifacts for this probe and the unmeasured fixture audit as well as target
programs; source-mode substitution is not a bytecode flush proof.

Both pre-alignment batch cohorts remain incomplete and preserved. The 16 KiB
cohort stopped at its first base visit (28 hits/3 compiler attempts); the separate
64/256 cohort stopped on base256 repetition3 (2 hits/4 attempts). Successful
visits must not be summarized alone as completed warm-cache performance. Equal
batch data/table starts still permit runtime-generated canonical-name dependency
offsets to diverge. These are safe fallbacks with material first-use cost, not
successful pure-hit coverage or a program-output failure.

## Source-cold proof requirements

Cold Offscript trials now verify their cache membership before the launch clock.
`all_empty` rejects any artifact file. `runtime_only` requires only runtime-prefixed
files, including a manifest and native runtime artifact, with path/length/SHA
identities exactly matching the separately recorded successful runtime seed.
The seed's complete hashes, source cache and warm-record hash are preserved in
`runtime-seeds.json`. Initial trial membership is retained in each sample;
preflight failures preserve their membership evidence without launching an
engine. A runtime warm script's unit artifacts are never copied into a cold
trial. Seeding requires the integrator's explicit setup/measurement permission.

The native cache is explicitly enabled for cold trials so first-use publication
cost remains included. After execution, both compiler and program-native phases
must appear, with no cached top-unit mapping. Lazy events must all be actual
misses, with at least one recorded compiler attempt each; retry counts are
preserved and summed, not rewritten to one. Expected batch counts come from the
matching successful functional proof. Existing positive-request/state-event
reconciliation still applies; only the named zero-request control may have no
events. Eager source-cold rows likewise require frontend/native phase evidence.
Every failed process/result/state assertion retains the original raw sample.

These checks do not flush OS page caches. Immutable source/binary hashing is
outside launch clocks and warms file pages. Runtime-only copies may likewise
warm their files; the state distinction is application-cache content, not
physical disk coldness. Stock QuickJS source rows execute source in a fresh
process in both labels; they have no separately prepared application bytecode
artifact or Offscript-style shared-runtime cache. Known-bytecode controls remain
learned-only with preparation costs reported separately.
