# R2: attributed shapes and property caches

The [R2 follow-up](shapes-r2-followup.md) supersedes this initial handoff: it
fixes the constructor/application regressions, removes secondary tables and
provides additional shape headroom. Measurements below are historical.

Measured on 2026-11-04. Reference: `328ad430`. Runtime candidate:
`b10aa3d27ee1f675cfbe8ab6ba839556281293ae`, including the merge of
`test262/trunk` (`917ec7f4`) in `89bdecda`. This is a full-stack handoff;
use the subsequent fixes with the initial four feature commits.

## Implementation and cost model

Property reads and writes execute inside Wasm. The recurring avoidable work was
following a shape's key array to validate a slot, walking prototype chains, and
creating dictionary entries for non-default descriptors. No host crossings were
added. Cache hits allocate nothing and read/write the live values array.

* `d0f2715d`: Shapes include immutable descriptor attributes and accessor slots.
  A null attributes array proves that every field is ordinary writable,
  enumerable, configurable data. Non-default attributes allocate metadata on
  demand. Transitions include attributes; reconfiguration and deletion rebuild
  the affected suffix in property order. Accessor values retain their getter
  and setter and execute with the original receiver. Freeze/seal transform a
  compact shape once instead of materializing every descriptor.
* `04f013cf`: Own data reads and writable own data stores compare an immutable
  shape ID and access a separately cached slot. The slot is independent of the
  older generic receiver hint, so primitive/function/exotic accesses at the same
  site cannot corrupt it. Accessors and exotic receivers use the general path.
* `32fd9c59`: Inherited compact data caches use the watched-prototype epoch as
  a validity cell, the receiver shape, actual first-prototype identity, and a
  cached holder/slot. Hits read the holder's current value without walking the
  chain. Structural changes, attribute changes, materialization, and prototype
  replacement invalidate the epoch. The holder-reference array is agent-wide,
  matching the numeric records across realms.
* `56034d6f`: Each site has one primary own shape and up to three secondary
  shapes in a bounded, direct-mapped table. Collisions replace a row; a fifth
  shape uses the validated-slot/general fallback. The primary remains stable.
* `fdc744b1`: Descriptor attributes occupy existing shape padding; the last
  field's flags share the count word. A shape remains 48 bytes. Metadata-word
  accounting charges both keys and attributes to the existing budget.
* `9d6d3d4b`: Restore builtin protectors, compact String method access, and the
  existing megamorphic fallback. Filling a cache from a validated slot is
  necessary: otherwise common first-field reads never warm the shape cache.
* `629ccc15`: Extend the existing ignored heap census probe to run linked
  workloads and reference portable units under the same host.
* `89bdecda`: Merge `test262/trunk`; update the linked-unit site stride with
  the merged runtime.
* `8c2eca9c`: Direct-prototype data reads/methods first compare the live holder
  shape. Different prototypes sharing that shape read their own live values.
  A key-validated fallback handles a shared call site visiting different
  prototype shapes; deeper chains retain the validity-cell cache.
* `ef7337ba`: Keep default-attribute assignments on direct paths and add
  constructor/store regressions. The following commit supersedes its inline
  append experiment, which increased the cost of all own stores.
* `7277b892`: Keep the own-store entry small; tail-call secondary handling.
  Cache constructor stores shadowing writable compact prototype data. This is
  a distinct proof (`1024 + depth`) from read absence (`512 + depth`), so a
  read at a shared site still sees the inherited default. Watched mutations
  invalidate both proofs. Present dictionary properties and exotic prototypes
  do not qualify.
* `b10aa3d2`: A full matching own-shape row cannot learn a fifth shape; skip
  repeated cache-fill calls on its validated-slot hits. Cleared primary slots
  and colliding rows still warm normally. The eight-shape probe drops from
  318.63 to 289.75 instructions/operation for this final change alone.
* `d58f839a`, reverted by `bde10057`: Promoting a fifth-shape site past all secondary
  probes increased the eight-shape probe from 289.75 to 297.38 and the four-shape
  probe from 266.51 to 269.50. Lost secondary hits and the additional mode check
  outweighed saved probes; retain the guarded fallback instead.

Default stores avoid allocating attribute arrays or calling the per-slot flags
helper. Shape misses and reconfigurations can copy bounded key/attribute arrays;
ordinary hits do neither. Suffix rebuilding can create unused intermediate
shapes, but all transitions share the existing bounded table and metadata budget.
Compact transitions still require positive canonical runtime names. Symbols,
noncanonical names and indexed/exotic operations retain the existing fallback;
linked-unit name relocation is unchanged. Numeric cache entries identify shapes
and sites, without introducing a second spelling or key-identity domain.

## Instruction measurements

Both release executables were built through `scripts/agent-cargo.sh`, in separate
`target/r2-reference` and `target/r2-candidate` directories. The wrapper fixes the
profile name to `test262`; command-line profile overrides inherit `release` and
set all package optimization levels to 3. The reference was built before edits.
Test/performance runs use immutable executable copies, avoiding input changes
while a test inventory is running. All caches, logs, profiles and scratch files
are inside this worktree.

`bench/objects/op-costs.py --offscript <release executable>` used CPU 14 for the
reference and CPU 12 for the candidate, with three samples, subtracting an empty
loop. Counts are instructions per operation;
the empty-loop row itself is not subtracted. V8 is Node 26.13.0 with `--jitless`.
The V8 column is from the final paired probe (its measurements have some spread
between runs).

| Operation | Reference | Candidate | V8 jitless |
| --- | ---: | ---: | ---: |
| Empty loop | 32.00 | 32.00 | 131.64 |
| Own read | 83.01 | 80.00 | 56.09 |
| Own write | 187.01 | 172.00 | 84.16 |
| Inherited read | 220.01 | 117.00 | 79.75 |
| Four-shape read | 317.51 | 266.51 | 208.41 |
| Direct call | 61.00 | 61.00 | 190.90 |
| Method call | 222.01 | 215.00 | 240.75 |
| Literal | 1809.94 | 1751.51 | 1118.02 |
| Array read | 143.01 | 143.00 | 129.84 |
| Boxed add | 149.01 | 145.99 | 160.70 |
| String equality | 196.01 | 196.00 | 91.39 |
| String concatenation | 1630.98 | 1637.12 | 564.23 |
| Map get | 2568.10 | 2675.21 | 1112.43 |
| Global const read | 255.01 | 252.01 | 82.80 |
| Global var read | 114.01 | 111.01 | 69.89 |
| Closure const read | 99.01 | 96.00 | 83.63 |
| Closure call | 136.01 | 136.00 | 210.43 |
| Three-field constructor (extra probe) | 1125.44 | 1281.59 | 705.54 |
| Eight-shape read (extra probe) | 271.74 | 289.75 | 228.58 |

Own read improves 3.6%, own write 8.0%, inherited read 46.8%, and four-shape
read 16.1%. These paths still exceed V8 jitless. Type checks, Wasm GC reference
loads, fallback selection, and secondary probes remain; a shape comparison alone
does not describe the full caller cost. The Map probe regresses 4.2%. The added
eight-shape probe regresses 6.6%
against the original runtime, and the three-field constructor probe regresses
13.9%. Its rejected inline append alternative increased ordinary own-store
cost and failed the Zoo instruction gate. These are remaining costs, not V8
parity or a uniform improvement. Both extra probes use the same two-million
iteration count, CPU 12, and three samples for reference and candidate.

Real workloads use the benchmark harness's one-iteration drivers, two measured
samples, and setup-subtracted instructions. Baseline Acorn was rerun after a
fetch/harness error; the successful rerun is used below. RSS is measured
separately with `bench/memory/run.py`: cached whole-process peak, one iteration,
base then candidate, no compilation. File-backed residency varies with host
load, so small RSS differences are not evidence of a heap-layout change.

| Workload | Reference G instructions | Candidate G instructions | Change |
| --- | ---: | ---: | ---: |
| app-objects | 0.564 | 0.582 | +3.1% |
| app-mapset | 0.934 | 0.960 | +2.8% |
| tooling-acorn | 6.799 | 7.208 | +6.0% |
| tooling-babel-parser | 8.390 | 8.126 | -3.2% |
| tooling-esprima | 8.450 | 8.568 | +1.4% |
| tooling-uglify | 6.646 | 6.719 | +1.1% |
| tooling-terser | 4.656 | 4.502 | -3.3% |
| tooling-source-map | 5.758 | 5.781 | +0.4% |
| octane-typescript | 18.463 | 19.049 | +3.2% |

| Cached process peak RSS, MiB | Reference | Candidate |
| --- | ---: | ---: |
| app-objects | 34.5 | 32.9 |
| app-mapset | 31.5 | 31.7 |
| tooling-acorn | 124.7 | 124.9 |
| tooling-babel-parser | 126.9 | 127.4 |
| tooling-esprima | 137.2 | 137.3 |
| tooling-uglify | 99.1 | 99.9 |
| tooling-terser | 52.9 | 46.6 |
| tooling-source-map | 45.2 | 45.7 |
| octane-typescript | 110.4 | 112.2 |
| zoo-raytrace | 25.0 | 25.3 |
| zoo-richards | 23.2 | 23.7 |
| zoo-navier-stokes | 26.3 | 26.3 |
| zoo-deltablue | 23.8 | 24.1 |
| zoo-splay | 128.3 | 128.8 |
| zoo-crypto | 26.1 | 26.1 |

These are mixed application results, not a general property-access speedup.
Profiles motivated keeping direct prototype reads, default assignments and
builtin protector paths out of the larger general helpers. In particular,
Raytrace constructs objects shadowing prototype fields: recording a writable
shadow proof removes repeated chain walks without treating inherited data as
absent. Inlining that append logic into every own store was rejected because
it regressed Richards. Further parser work needs profiles rather than assuming
the four microbenchmarks predict application cost.

The remaining constructor overhead warrants a smaller guarded append path that
does not enlarge ordinary own-store frames. The measured eight-shape regression
also warrants studying a cheaper megamorphic dispatch; the attempted promotion
policy lost useful secondary hits and was reverted. TypeScript's additional
1,383 shapes and 223 remaining entries justify measuring transition reuse and
shape lifetimes before increasing the table cap. Finer prototype validity cells
would reduce unrelated invalidation, but this work did not measure an
invalidation-heavy application bottleneck that would justify their added state.


The final Zoo gate passed on separate release builds, with the requested CPU
pair and strict 5% score / 15% compile / 2% output budgets (the default 3%
instruction budget also passed):

```sh
python3 scripts/perf-gate.py \
  --offscript target/r2-scratch/offscript-saturated-release \
  --reference target/r2-reference/test262/offscript --cpus 14,15 \
  --repetitions 9 --compiles 11 --score-budget 0.05 --compile-budget 0.15 \
  --output target/r2-scratch/perf-handoff.json
```

| Zoo workload | Reference G instructions | Candidate G instructions | Instruction change | Score change |
| --- | ---: | ---: | ---: | ---: |
| raytrace | 1.740 | 1.486 | -14.6% | +17.6% |
| richards | 1.092 | 1.116 | +2.2% | +0.6% |
| navier-stokes | 2.269 | 2.269 | +0.0% | -2.3% |
| deltablue | 1.379 | 1.332 | -3.3% | +3.7% |
| splay | 1.114 | 1.045 | -6.2% | -1.4% |
| crypto | 1.307 | 1.251 | -4.3% | +2.7% |

These use the gate's fixed iteration drivers and subtract setup; their iteration
counts differ from the one-iteration memory fixtures. Compile instructions grow
about 0.2%, the largest compile-time increase is 1.4%, and the largest output
increase is 0.4%. String append scaling is 3.99 versus 4.00.

Shorter repeats had noisy timing failures: the five-score run failed only the
Navier–Stokes score; the first nine-score run passed all instruction and score
checks but failed Richards compilation at +16.6%. Repeating with 11 alternating
compile samples passed every check. The committed measurement artifact retains
those earlier final-source failures as well as the successful complete gate.

## Memory and limits

The census uses a full GC after execution. For the small-object experiment,
5,000 retained objects are compared with the same array retaining nulls; shared
shapes and common values are warmed before measurement. This measures live
object storage separately from allocator capacity, compilation, and code.

| Two-field object | Reference live bytes/object | Candidate |
| --- | ---: | ---: |
| Plain | 72 | 72 |
| Frozen | 120 | 72 |
| Sealed | 120 | 72 |
| Non-enumerable field | 120 | 72 |
| Accessor field, shared getter | 144 | 96 |
| Prototype-like non-enumerable constructor | 120 | 72 |

TypeScript linked-runtime census, same host and workload:

| Metric | Reference | Candidate |
| --- | ---: | ---: |
| Non-root shapes | 14,778 | 16,161 |
| Key + attribute words | 67,029 | 74,899 |
| Shape GC bytes (including root) | 709,392 | 775,776 |
| All I32Array GC bytes | 343,544 | 384,632 |
| Property descriptor GC bytes | 88,008 | 53,832 |
| Total live GC bytes | 1,856,360 | 1,926,416 |

The 16,384-shape limit is unchanged: TypeScript has only 223 transitions left.
The cached TypeScript process's GC capacity/residency rises from 69.1 to
70.1 MiB, while resident linear memories rise from 1.04 to 1.13 MiB. Terser's
GC capacity/residency falls from 17.2 to 11.3 MiB. These process measurements
include allocator capacity and garbage awaiting collection; the census above
instead measures live data after a full GC.
The 64-key object limit and 262,144-word metadata budget are unchanged. Attribute
transitions consume the same budgets as data transitions, preventing unbounded
growth; hitting a limit still materializes a dictionary. Shared arrays preserve
immutable prefixes and do not copy on cache hits. The shape table and its
metadata live for the runtime's lifetime; IDs are not recycled.

Sites grow from 24 to 32 bytes (+8 per site), including linked-unit relocation
and clearing. The shared own-polymorphic table reserves 1,024 x 32 = 32 KiB of
linear memory and contains no GC references. Inherited-holder numeric records
grow from 12 to 16 bytes (+4 KiB total). Their existing lazy reference array
retains at most 1,024 holders; stale holders can remain until replacement or
runtime teardown. A coarse epoch invalidates unrelated inherited caches too.

Function property maps, Promise/RegExp prototype protector cells, and RegExp
instance `lastIndex` retain dictionaries because existing optimized builtins
hold mutable descriptor identities. Ordinary user function prototype objects,
including non-enumerable `constructor`, remain compact. Porting those builtin
protectors to immutable shapes/slots is separate work. Accessors still allocate
their accessor pair, and observable descriptor APIs still materialize descriptor
objects. Proxies and exotic objects retain their correct general paths.
Compact deletion still shifts a bounded suffix and clears the vacated value
slot; value-array capacity can retain at most 64 slots. Reconfiguration copies
bounded metadata prefixes and retains interned transitions for the runtime's
lifetime, rather than creating a second unbounded cache.

## Validation and artifacts

After merging `test262/trunk`, the complete required Rust/JS command passed on
the restored final source (`bde10057`, runtime code identical to `b10aa3d2`):

```sh
OFFSCRIPT_JS_VARIANTS=default,unoptimized scripts/agent-cargo.sh test \
  --lib --test js_regressions --test pipeline --test retained --test buffers \
  --test modules --test cli --test benchmark
```

There were 299 library passes (15 ignored), 596 JS case passes, and 56 selected
integration passes. `scripts/agents.py check --path .` and `git diff --check`
passed. The final Test262 executable was frozen from `b10aa3d2`; reverting the
rejected promotion restores exactly that runtime source.

| Test262 selection | Configuration | Pass | Existing non-pass | New trunk-pass failures |
| --- | --- | ---: | ---: | ---: |
| Required Object/Reflect/Proxy/Function/Array/JSON and language paths | optimized | 35,383 | 70 | 0 |
| String, RegExp, Promise | optimized | 7,479 | 0 | 0 |
| Stratified sample | optimized | 559 | 0 | 0 |
| Stratified sample | unoptimized | 559 | 0 | 0 |

The 70 existing non-passes are 62 runtime failures, four crashes, and four
unsupported variants. Every result was compared by `path|mode` against
`/data/ferro-agents/trunk-status.json`; no previously passing variant stopped
passing. The required language selection includes object/class/assignment/
delete/in/instanceof/super expressions and class/for-in statements.

Runtime changes have five JS regression files with exact stdout
checked against the specified Node executable: `shape-attributes`,
`shape-identity-sites`, `prototype-validity-sites`, `shape-builtin-paths`, and
`shape-constructor-stores`. They cover descriptor changes, enumeration/deletion,
freeze/seal, getter receiver and setter dispatch, strict writes, multiple shapes,
mixed receiver kinds, same-shaped receivers with different prototypes,
materialization, reparenting, and constructor shadowing. Realm coverage comes
from the runtime tests and Test262.

Local evidence is under `target/r2-scratch/`: `op-before`, `op-saturated-release`,
`workloads-before`, `workloads-before-more`, `workloads-saturated`, `memory-saturated`,
`census-typescript-{base,saturated}`, `layout-pair`, `gate-saturated`,
`test262-saturated-*`, and `perf-handoff*` (appropriate `.json`, `.txt` or `.log`
extensions). The committed measurement artifact contains the final numeric
tables and source identities; Test262 records are written with
`scripts/test262-progress.py record`, without editing the shared progress ledger.

The canonical progress recorder rejects unoptimized runs as non-shipping
measurements. The unoptimized sample is therefore retained in the measurement
artifact and raw report, with the three optimized reports recorded by the
required script. No shared progress ledger or runner was changed.

Numeric results, input fingerprints and completed Test262 summaries are in
[the measurement artifact](benchmarks/shapes-r2-2026-11-04.json). The report and
records are committed after testing; intermediate feature commits were not each
separately certified against the complete final merge gate. Merge the full stack.
