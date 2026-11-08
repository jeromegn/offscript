# Reduce cached process startup

Branch `agent/prep-wall`, session base `e8e8765e` after merging
`test262/trunk`. Measurement reference: the supplied main binaries at
`92eb6800`. Same-source RELA and RELR-only controls are also retained locally.
The absolute <=4 ms CLI CPU / <=7 ms probe wall targets remain unmet.

## Changes and cost model

- Optimized Linux x86-64 package executables now default to
  `-Wl,-z,pack-relative-relocs`. This includes the CLI and examples.
  `FERROSCRIPT_ELF_RELR=0` at build time restores ordinary relocations.
  Other platforms and optimization levels retain their previous settings.
- Wasmtime's engine-owned recursion-group interning set and module-owned
  GC trace-index map use randomized `foldhash::fast::RandomState` instead
  of SipHash. Cached runtime loading hashes every structural type group;
  avoiding expensive hashing saves work on every new process/engine.
- Full structural equality, borrowed lookup keys, canonical type identity,
  refcounting, locks, fallible allocation and removal paths are unchanged.
  No new cache, roots, copies, decoded representation or host/Wasm crossings.
  Seeds live with the existing tables; allocation/capacity policy is unchanged.
  Foldhash already exists in the dependency graph. It is randomized but is
  not a cryptographic hasher; this does not retain SipHash's attack resistance.
- No serialized layout or unit format changes; no cache identity bump needed.
  Existing executable build identities still separate native runtime caches.

RELR reduces CLI relocation metadata from 1,716,744 bytes to
3,408 bytes of RELA plus 20,368 bytes of RELR; probe metadata goes from
859,848 to 2,472 + 9,368 bytes. Relocated writable pointer storage remains.
The final CLI is 85,845,728 bytes versus 87,529,672 for same-source RELA;
fast hashing adds 8,880 bytes over RELR alone. This is code/file size evidence,
not a resident-memory claim.

Eager binding remains enabled. A 301-pair randomized `-z now`/`-z lazy`
comparison gave 5.967/5.953 ms CLI CPU, with only ~10K instructions saved.
For the same lazy ELF, forcing `LD_BIND_NOW` versus leaving it lazy gave
9.966/10.023 ms. There is no demonstrated lookup-time win to justify changing
binding policy; an initially large apparent win disappeared on repetition.

## Measurements

Release CLI/probe built only through `scripts/agent-cargo.sh rustc --profile
release`, with build affinity excluding measurement cores and their siblings.
Receipts and control binaries: `target/startup-default/`. Measurements use
CPU 15 with its shared flock; instruction counts were repeated on CPU 14
with that core's lock. Each binary seeds its own runtime cache. Sharing main's
seed with another build caused cold compilation and those page results were
excluded (`page-cold-invalid.*`). Shared-host timing varied substantially.

Whole-process startup, 31 repetitions, user instructions (CPU 15):

| Workload | Main | Same-source RELA | RELR only | Final |
| --- | ---: | ---: | ---: | ---: |
| CLI `run --tiered` print(0) | 37.568M | 37.569M | 37.646M | 31.909M |
| Bowser probe print(0) | 75.673M | 75.673M | 75.683M | 69.591M |

Final versus main: **-15.1% CLI**, **-8.0% probe** instructions. CPU 14
repeated these totals within 0.01%. RELR itself slightly increases decode
instructions; hashing supplies the instruction win.

Interleaved main/final medians (wall includes spawnrss/taskset overhead):

| Selection | CLI wall ms | CLI CPU ms | Probe wall ms | Probe CPU ms |
| --- | ---: | ---: | ---: | ---: |
| 51 repetitions | 8.729 -> 8.316 | 7.786 -> 7.335 | 15.111 -> 14.874 | 14.014 -> 13.808 |
| 101 repetitions | 10.569 -> 10.204 | 9.495 -> 9.023 | 18.935 -> 18.657 | 17.685 -> 17.345 |

CLI CPU improves 5–6%; probe CPU improves 1–2%. Fast hashing adds little
measurable wall/CPU improvement over RELR alone despite its instruction win.
Do not extrapolate absolute timing between these host-load windows.

Nine interleaved page repetitions, runtime warm and script units cold:

| Metric | Main | Final |
| --- | ---: | ---: |
| Whole-process user instructions | 1,225,204,388 | 1,209,782,055 |
| Wall median | 222.1 ms | 212.1 ms |
| CPU median | 219.6 ms | 209.6 ms |
| Least peak RSS | 65,556 KiB | 65,376 KiB |

Same-source RELA page instructions: 1,215,591,270; final is another 0.48%
lower. RSS is essentially unchanged. The supplied main comparison also
includes the already-landed Oxc improvement merged at session start.

`bench/tier0/prepare-measure.py`, three repetitions, Bowser total window:

| Source | Main instructions | Final instructions |
| --- | ---: | ---: |
| base.js | 919,445,992 | 909,316,855 |
| typescript.js | 1,386,315,019 | 1,370,151,325 |

Same-source RELR-only totals were 909,441,299 / 1,370,152,433: preparation
windows are effectively unchanged by fast hashing.

`tools/rss-measure.py`, seven interleaved repetitions: base.js peak RSS
65,564 -> 63,612 KiB; TypeScript 89,772 -> 87,376 KiB. CPU medians (sum of
separate user/sys medians) were 122.0 -> 119.8 ms and 196.0 -> 191.1 ms.
Small-process RSS deltas below 3 MiB are not claimed as a win.

`tools/vs-quickjs.py` was run against main and candidate; see `vsq-*` receipts.
The final seven-run candidate/QuickJS wall medians were: print(0) 15/2 ms,
base.js 198/237 ms, TypeScript 332/359 ms, page 164/168 ms. An earlier
candidate pass had TypeScript at 312 ms versus QuickJS 247 ms, while the
interleaved CPU measurement above was 191 ms. Do not extrapolate broad
wall-time superiority from this noisy host session.

## Correctness and integration

- Six build-script configuration checks pass: default, explicit opt-in,
  opt-out, other architecture, test profile, and other OS.
- Both focused quick-module cache/replay/serialization library tests pass.
- Encode-checked linked corpus at threshold 2: six variants, 80 interpreter
  entries, 28 compilations, zero failures.
- Independently linked corpus at infinity: six variants, zero regressions.
- Corpus filter: `tier0-linked-units,tier0-site-closures,tier0-named-site-closures`.
- Test262 `built-ins/Reflect/apply`: 18/18 variants pass both unoptimized and
  optimized. Use that directory for lane-check selection.
- No checkpoint gates or completed full-corpus runs. Final diff/agent checks
  pass.

## Deployment and next step

RELR requires a capable linker and loader (glibc 2.36+). Older deployments
must opt out while building. Dependency build-script link flags do not
propagate: Bowser must add `-C link-arg=-Wl,-z,pack-relative-relocs` to its
final link. See `docs/embedding-startup-layout.md`; its optional placement
script configuration remains independent.

The new startup profile still attributes about 12% of user samples to loader
relocation, 3.4% to structural type hashing, about 3% to string-pool sorting,
2.3% to `func_loc`, and 1.5% to UTF-8 validation. Guest built-in initialization,
module metadata decoding, malloc/memcmp and syscall time remain. Profile includes
both `ferroscript` and renamed `ferroscript-gue` threads; filtering only the
former misses runtime work. Next: remove repeated trusted string-pool sorting
or metadata validation with format-compatible guarded paths, and measure
remaining loader lookup work before changing binding policy.
