# Release optional native modules with their last owner

Based on `test262/trunk` at `8dc3af41`. One deliverable: remove process-cache
roots that kept departed realms' native modules and engines alive. No probe
phases, warm-up scripts, engine settings or artifact formats changed.
Raw builds, profiles and measurements are in `target/private-live/`.

## Attribution before changing ownership

Current cached Bowser startup has a **2,155,691-byte requested malloc peak**;
the largest captured blocks include instance storage (155,692), decoded native
string text (150,826), compiled function locations (71,344), exports (66,432),
function types (65,168) and manifest entity indexes (64,720 bytes).
The malloc-size histogram/backtraces are `before-heap.txt`. It excludes direct
Wasmtime mappings, allocator overhead/free capacity and the profiler's storage.
This does not establish a 10 MiB temporary private malloc peak on current trunk.

`mallinfo2` and `/proc/self/smaps` show that removing the runtime image and
adding idle preparation-pool trimming already landed. Owned runtime image:
**zero bytes** in both controls here. Repeating the old image change would not
save another 1.5 MiB. At small-script live output, free allocator capacity is
mostly fragmented or already nonresident; diagnostic trimming saves nothing
in the control. After realm/thread teardown, freed capacity is material.

A first experiment weakened only the fixed-entry cache: live malloc at teardown
fell just 4 KiB. The other root was `engines::MODULES`: four optional native
modules per engine and four engines, all strongly retained. Both caches must
release their modules to let the engine and its type registry disappear.

## Change and cost

Wasmtime's additive `ModuleWeak`/`Module::weak` API uses ordinary Arc weak
references. Fixed-entry and optional-engine caches now keep weak module handles;
optional-engine identity uses `EngineWeak`. Wasmtime stores already own their
instantiated modules, so active realms and explicit Module handles still share
native metadata. Dropping the last owner immediately releases module contents.
An expired entry reloads the existing native disk/distribution cache on demand.
Embedders receive this behavior by default.

Bounds remain eight fixed entries and four engine slots with four optional
modules each. Weak control blocks and fixed-entry key bytes remain within these
bounds until replacement/another lookup. No source, Store or strong Engine root
is added. Lookups do bounded atomic weak upgrades; they allocate/copy nothing on
a hit. Optional lookup occurs on first use in a realm, not each RegExp operation.
The fixed-entry cache preserves its existing LRU ordering and exact Engine,
compiler-mode and code-byte guards. A host repeatedly destroying every Store
must reload metadata instead of benefiting from process-long strong retention.
Native code remains reusable from disk; active stores remain safe during expiry.

## Private memory, KiB

Linux/glibc; warmed/fsynced caches, CPU 15 under its measurement lock. A diagnostic
samples at JSON output, after three seconds idle with the realm alive, then after
realm/compiler-thread destruction. The final trim is diagnostic, not a new
synchronous policy. These are matched trunk/candidate builds.

| Resident private dirty | Trunk | Weak caches |
| --- | ---: | ---: |
| print(0), live output | 3,856 | 3,804 |
| print(0), realm alive after idle | 3,856 | 3,756 |
| print(0), teardown | 3,152 | 3,052 |
| print(0), diagnostic trim after teardown | 2,180 | 1,840 |
| base.js, live output | 32,892 | 32,752 |
| base.js, realm alive after idle | 27,356 | 27,264 |

The teardown private-dirty partition is: file-mapping COW **656 -> 652**, main
stack **32 -> 28**, unused resident allocator pages demonstrably reclaimable by
trim **972 -> 1,212**, and remaining anonymous resident pages **1,492 -> 1,160**.
The last category includes live heap, allocator fragmentation, TLS and other
stacks. It is not all live malloc. Owned runtime image remains zero.

Separate logical allocator accounting at teardown: live arena chunks
**876 -> 673 KiB**, free arena capacity **1,508 -> 1,667 KiB**, malloc mappings
zero. These byte counts are not a resident partition. At live output, live arena
chunks are **2,242 -> 2,129 KiB**, free capacity **266 -> 335 KiB**, other malloc
mappings **148 -> 148 KiB**. The candidate's requested allocation peak is
**2,134,735 bytes**, only 20,956 bytes lower: this is chiefly a lifetime fix.

The 25 MiB startup-peak and 2 MiB live-realm private-dirty targets remain unmet.
The 1,840 KiB figure requires teardown plus reclamation; it is not live-realm
memory and is not a claim that normal process exit automatically trims again.

## Preparation and page measurements

Release builds through `scripts/agent-cargo.sh rustc --profile release`, with
the wrapper's test262-cache feature on both matched sides. Compilation excluded.
Nine interleaved `tools/rss-measure.py` runs, least RSS and median process CPU:

| Bowser workload | Trunk RSS KiB | Candidate | Trunk CPU ms | Candidate |
| --- | ---: | ---: | ---: | ---: |
| print(0) | 32,220 | 32,096 | 13.37 | 12.87 |
| base.js | 61,680 | 59,536 | 140.45 | 136.80 |
| typescript.js | 86,116 | 83,476 | 236.18 | 242.47 |

Small RSS movement is below host noise. Much of the large-script RSS reduction
can be released shared mappings; private savings are the smaller figures above.
Seven matched prepare-measure runs, Bowser total window, median instructions:
base **895.521M -> 895.543M**, TS **1,351.499M -> 1,351.647M**. Median cycles:
base **487.094M -> 493.896M** (+1.4%), TS **848.894M -> 854.300M** (+0.6%).
No preparation speedup is claimed. Probe ELF grows 2,048 bytes (0.0033%);
matched CLI grows 2,304 bytes (0.0027%).

Supplied main binaries resolve to `72d20271`, older than this session's trunk.
Against that probe, nine-run least RSS is print **31,732 -> 29,756 KiB**, base
**61,044 -> 56,636**, TS **85,412 -> 81,180**; CPU **13.39 -> 12.80 ms**,
**140.16 -> 139.55**, **231.54 -> 232.55**. These include already-landed work.
Seven-run vs-QuickJS candidate / QuickJS peak MiB and wall seconds: print
**29.1 / 3.5, .014 / .002**; base **55.7 / 34.9, .135 / .169**; TS
**79.4 / 66.2, .230 / .248**; CLI page **64.5 / 35.1, .206 / .188**.
The separate old-main window has page .166 / .168, demonstrating host drift;
use the matched page comparison below to assess this patch.

Matched CLI page: 15 interleaved runs give trunk/candidate wall **.211/.221 s**,
CPU **203.6/221.7 ms**; a 21-run repeat gives **.207/.215 s**, CPU
**201.2/215.2 ms**. The repeat's separate seven-run counter window gives median
instructions **1,188.466M/1,188.709M** (+0.020%) and cycles
**756.313M/709.082M** (-6.2%). Wall is 4–5% worse in both batches despite the
opposite cycle result in the counter window. This timing effect is unresolved;
no page speedup is claimed, and the integrator's gates remain necessary.

## Validation and next step

Both new cache lifetime/reload tests and `engines_load_on_first_use` pass.
Test262: **118/118 variants** at ordinary and optimized settings. Integrator
selection: `built-ins/RegExp/prototype/test`,
`built-ins/String/prototype/normalize`. `scripts/agents.py check --path .` and `git diff --check` pass.
No checkpoint gates or full corpora run.

Next: attribute the remaining live metadata and fragmented capacity rather than
more tiny field packing. Base teardown still has a 2,662,400-byte malloc mapping
and substantial fragmented arena capacity; source-registry lifetime is a larger
lead, but changing it must preserve reusable artifacts and Function.toString.
