# Bowser floor: precompute immutable Intl locale work

Branch `agent/mem-retained`, local control `a996821e` after the required
`test262/trunk` merge. **The 24 MiB / 1.2k-fault target remains unmet.**
This is a small startup instruction/allocation reduction, not an RSS win.

## Cost and change

The probe explicitly executes RegExp, Intl, Temporal and normalization in a
throwaway Store before measuring. Library engine loading is already lazy;
removing that warm-up would change the workload. Native modules already use
`Module::deserialize_open_file`, not a native-code Vec copy. The public
mutable `Runtime.wasm` Vec remains required by this embedding API.

The first Intl lookup previously parsed the entire supported-locale list,
expanded likely-region/script aliases and retained a `BTreeSet<String>` for
the process lifetime. The same immutable ICU data and locale selection are
available to `crates/intl-host/build.rs`. It now performs that exact one-pass
expansion at build time. Runtime membership uses a binary search of the blob;
no decoded list, tree, cache invalidation or extra lifetime is needed.

A bit per sorted tag records whether ICU canonicalizes that exact tag to
itself. Only those exact identities bypass runtime parsing/canonicalization.
Other casing, extensions, aliases, invalid strings and unlisted tags use the
existing general path. Returned strings retain independent ownership.
Exact payload requests also search the borrowed request key directly;
fallback keys still allocate when a locale changes. Host/Wasm crossings,
payload ownership, checksums, locale selection and observable order are unchanged.

Default data expands 132 tags to 171. The blob grows **522 bytes** and the
canonical bitset is **22 bytes**, replacing the tree and its owned strings.
The private generated data layout changes with the build; no public Wasm,
unit serialization or lazy-cache identity changes. Non-default locale builds
use the same generation algorithm, but were not built in this session.

## Measurements

Scratch, frozen binaries/hashes, scripts and full samples are under
`target/bowser-floor-current/`. Builds use `agent-cargo.sh` with release-equivalent
profile overrides. Measurements use CPU 14 under its host measurement lock,
one compiler/Rayon thread, fixed caches warm and script units cold. Build work
is excluded. Supplied main was frozen from the probe/CLI symlinks at `9dc1de08`;
main-relative changes include merged work and are not this patch's effects.

Eleven interleaved process samples using `tools/rss-measure.py`:

| Source | Control → candidate faults | Least peak KiB control → candidate |
| --- | ---: | ---: |
| print(0) | 2,146 → 2,116 | 32,832 → 34,872 |
| base.js | 16,504 → 16,468 | 72,736 → 74,624 |
| typescript.js | 23,706 → 23,517 | 98,328 → 100,380 |

An earlier nine-pair run gave faults 2,063 → 2,029; 16,409 → 16,395;
23,617 → 23,654. Its initial samples overlapped a correctness process and
are secondary evidence. Larger-script fault deltas are inconsistent.
Small-process RSS varies by 2–3 MiB on this host; **no RSS reduction is shown**.

Seven interleaved whole-process print perf samples: median instructions
**78,463,773 → 78,158,486 (-0.39%)**, cycles 34,739,887 → 34,495,871,
user faults 1,749 → 1,716. User-window faults differ from wait4 process faults.

Seven-run `tools/vs-quickjs.py`, faults / least peak MiB:

| Workload | Supplied main | Local control | Candidate | QuickJS-NG |
| --- | ---: | ---: | ---: | ---: |
| print preparation | 2,157 / 33.3 | 2,120 / 34.3 | 2,116 / 34.1 | 231 / 15.6 |
| base preparation | 16,803 / 72.5 | 16,476 / 73.3 | 16,474 / 72.9 | 8,602 / 34.9 |
| TS preparation | 23,830 / 97.4 | 23,679 / 98.2 | 23,673 / 97.9 | 16,638 / 66.2 |
| CLI page | 16,393 / 64.8 | 16,418 / 66.0 | 16,399 / 65.7 | 8,652 / 35.0 |

Control → candidate wall seconds: print .014 → .015, base .171 → .171,
TS .264 → .263, page .199 → .201. No broad speedup is established.

Three Bowser `prepare-measure.py` total windows (startup excluded):

| Source | Instructions before → after | User faults before → after |
| --- | ---: | ---: |
| base | 878,369,407 → 878,336,934 | 12,997 → 13,045 |
| TS | 1,334,935,901 → 1,335,195,559 | 17,079 → 17,241 |

Generated Wasm stays 285,282 / 355,899 bytes, entry text 4,096 bytes.
CLI ELF shrinks 6,408 bytes; startup text shrinks 2,496 bytes and ordinary
text 1,600 bytes; rodata grows 640 bytes. Those are file/section sizes, not RSS.

## Correctness and next step

A control/candidate tiered CLI comparison over every one of the 171 generated
tags produces byte-identical canonicalization, uppercase spelling, supported
lookup and Unicode-extension results. The new locale regression and existing
Intl number-format regression pass through the tiered CLI.

`agent-cargo.sh test --test js_regressions -- intl-build-locales` passes both
`default` and `unoptimized` variants (2/2). Test262 selections for lane-check:
`intl402/Intl/getCanonicalLocales` and
`intl402/NumberFormat/supportedLocalesOf` (use `--scopes intl402`). Both normal
and `FERROSCRIPT_AGENT_TEST_OPTIMIZED=1` runs pass 70/88 variants. All 18 failed
path/mode pairs also fail on the frozen local control; no passing variant was
lost. These are existing Intl.Locale/canonicalization gaps, not new failures.
`agents.py check --path .` and `git diff --check` pass. No checkpoint gate or
full corpus was run.

The remaining floor is principally the explicitly requested optional-engine
work, host/native code, runtime image and Store setup; this patch does not
remove those owners. Inspect the imported-memory engine data initialization
next: Wasmtime's documented COW initialization excludes imported memories,
which these lazy engines use. Any remapping design must preserve the runtime's
memory identity and avoid changing bytes the runtime has already written;
measure source/destination faults and resident sections before changing it.
No broader allocator policy, cache eviction or unsafe remapping is introduced.
