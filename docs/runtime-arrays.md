# Runtime arrays lane

## Protocol and scope

Six helper optimizations on branch agent/runtime-arrays, source baseline fd7aedb0.
Runtime-loop uses agent-cargo; runtime and script caches are primed untimed. Twenty
fixed-work workloads run concurrently on CPUs 20–29, exact instructions from perf
stat. Guest/helper self counts are sampled estimates; calls and instructions/call
are unavailable (N/A). Latest top 50:
`target/runtime-loop-work/arrays-store-fallback/report.md`. Only the session before
→ current delta isolates this lane; frozen main 9ac4339f includes inherited changes.
All scratch remains under target/. No layout, cache, persistent root or payload
copy is added. Added locals and repeated fallback validations are the remaining
costs; large-view specialization can add about 1% to an isolated small-Array path.

## Commits and isolated effects

| Commit / change | Matrix instructions G | Change | Native evidence |
| --- | ---: | ---: | --- |
| 146d237a split reads | 281.2382→278.3265 | -1.035% | split index 1,048→824 bytes |
| f56cd1b9 signed typed index | 278.3265→274.9405 | -1.217% | typed getter 1,952→1,877 bytes |
| 537917ad width-specific stores | 274.9405→274.6415 | -0.109% | typed setter 9,328→4,144 bytes |
| 511bc31d linear split reads | 274.6415→271.5380 | -1.130% | split index 824→1,568 bytes |
| eabd380d numeric Array stores | 271.5380→270.3778 | -0.427% | setter 1,320→1,176 bytes |
| 196b4151 direct fallback boxing | 270.3778→270.3922 | +0.005% | setter 1,176→1,184 bytes |

Signed saturation + unsigned bounds + exact round-trip retains -0 and rejects
fractions/NaN/oversized indices. Cast branches reuse references. Width-specific
stores preserve modulo, Float32, clamping and binary16 fallback. Large fixed linear
reads retain owner/storage/bounds checks; valid NaN returns a numeric pair. Holes,
prototypes, callback/frozen state, tracking/shared/detached views and general
receivers use existing fallbacks. Number construction stays visible to pooling.

Focused micros (ready runtime and unit priming, 3 interleaved runs, CPUs 26/28):
- Float32 million-store kernel: 0.517686→0.502685G (-2.90%); identical output.
- Million large Float64 NaN reads: 0.867923→0.257385G (-70.35%); faults 1,598→1,332.
  Avoids one transient Number per read; ~2 MB RSS difference is below noise.
- Bowser/no-inlining Object stores: 1.828834→1.808239G (-1.13%).

Core runtime native text: 8,638,464→8,634,368 bytes (-1 page). Runtime Wasm grows
about 0.04%. These are code/traffic wins; resident memory is not proven lower.

## Fixed-work matrix

| Workload | Frozen main G | Session before G | Current G | Isolated change |
| --- | ---: | ---: | ---: | ---: |
| box2d | 2.0382 | 1.9668 | 1.9668 | -0.00% |
| code-load | 5.4686 | 5.6464 | 5.6577 | +0.20% |
| crypto | 1.2421 | 1.1646 | 1.1377 | -2.31% |
| deltablue | 1.4908 | 1.4823 | 1.4823 | +0.00% |
| earley-boyer | 1.1711 | 1.1689 | 1.1689 | -0.00% |
| gbemu | 10.1140 | 9.8150 | 9.6782 | -1.39% |
| mandreel | 66.9875 | 63.4552 | 62.2483 | -1.90% |
| navier-stokes | 2.2450 | 2.1416 | 2.0287 | -5.27% |
| pdfjs | 3.8936 | 3.9915 | 3.9780 | -0.34% |
| raytrace | 1.5762 | 1.5374 | 1.5374 | +0.00% |
| regexp | 4.4444 | 4.4687 | 4.4687 | -0.00% |
| richards | 1.2903 | 1.2228 | 1.2228 | +0.00% |
| splay | 4.2929 | 4.3878 | 4.3878 | -0.00% |
| typescript | 17.6907 | 17.7584 | 17.7578 | -0.00% |
| zlib | 195.4591 | 159.4940 | 150.1402 | -5.86% |
| plb-binarytrees | 0.2485 | 0.2281 | 0.2281 | +0.00% |
| plb-nbody | 0.5071 | 0.4516 | 0.4516 | +0.00% |
| plb-spectral-norm | 0.7600 | 0.3911 | 0.3847 | -1.65% |
| page | 0.2702 | 0.4390 | 0.4398 | +0.18% |
| startup | 0.0372 | 0.0269 | 0.0270 | +0.05% |
| **Total** | 321.2275 | 281.2382 | 270.3922 | **-3.86%** |

## Release and memory validation

Final loop/release native text is identical for all nine runtime/engine objects
and all six release-check unit objects. Final release startup/crypto/zlib checks
pass; artifacts are in target/arrays-release6*. No Test262 runner or
suite was invoked. Full Rust library: 466 passed, 22 ignored. Focused standalone
default/unoptimized regressions pass. Encode-checked threshold 2 corpus: 10 cases;
independent inf: 10 cases; final follow-up rerun: 8 cases each, zero failures.

Preparation vs current main snapshot 53bb104e (CPU 26, 3 reps): base.js
0.864697→0.863852G; TypeScript 1.276259→1.271818G. Absolute-cache 5-rep RSS
base 59.7→60.0 MiB / TypeScript 81.2→81.4 MiB: below host noise. Cold page
instructions 0.342732→0.344250G, faults 11,301→11,283, RSS 63.70→65.70 MiB.
Cold start-up 26.098→26.308M, faults 2,849→2,827, RSS 39.65→41.64 MiB.
Page private dirty sampled at 1 ms: 40.79→38.93 MiB; start-up 12.66→13.06 MiB.
Sampling and shared-host noise prevent a resident-memory win claim.

Final release: quiet CPU 15, 3 repeats, ready runtime; shared-host wall-time noise:

| Workload | Wall s F / Q | Peak MiB F / Q | Faults F / Q |
| --- | ---: | ---: | ---: |
| print(0) preparation | 0.012 / 0.003 | 30.0 / 3.5 | 1,579 / 256 |
| base.js preparation | 0.179 / 0.233 | 59.9 / 34.9 | 9,956 / 8,631 |
| TypeScript preparation | 0.271 / 0.317 | 81.1 / 66.1 | 16,982 / 16,665 |
| Page | 0.135 / 0.159 | 65.8 / 35.1 | 11,381 / 8,679 |

## Zoo scores

CPU 14 under both host measurement locks, shared host, 3-run medians. Shipping
runtime and script units primed. Timed CLI is eabd380d (before the final
fallback-only change); final normal matrix changes +0.005%. Ratios are versus
the exact Zoo QuickJS-NG binary; scores are secondary to instruction counts.

| Score | QuickJS | Ferro default | Default / Q | Ferro tiered | Tiered / Q |
| --- | ---: | ---: | ---: | ---: | ---: |
| Richards | 1239 | 2095 | 1.691 | 2016 | 1.627 |
| DeltaBlue | 1203 | 2069 | 1.720 | 1986 | 1.651 |
| Crypto | 1246 | 2681 | 2.152 | 2650 | 2.127 |
| RayTrace | 2506 | 3992 | 1.593 | 3841 | 1.533 |
| EarleyBoyer | 3041 | 7171 | 2.358 | 6424 | 2.112 |
| RegExp | 418 | 884 | 2.115 | 837 | 2.002 |
| Splay | 3716 | 5866 | 1.579 | 6210 | 1.671 |
| SplayLatency | 11620 | 4193 | 0.361 | 4374 | 0.376 |
| NavierStokes | 1697 | 4741 | 2.794 | 3080 | 1.815 |
| PdfJS | 5448 | 7431 | 1.364 | 4406 | 0.809 |
| Mandreel | 983 | 1128 | 1.148 | 956 | 0.973 |
| MandreelLatency | 6310 | 8655 | 1.372 | 3096 | 0.491 |
| Gameboy | 8286 | 8280 | 0.999 | 5807 | 0.701 |
| CodeLoad | 23870 | 418 | 0.018 | 5104 | 0.214 |
| Box2D | 5518 | 6162 | 1.117 | 3971 | 0.720 |
| zlib | 2284 | 1942 | 0.850 | 1960 | 0.858 |
| Typescript | 14992 | 26714 | 1.782 | 14377 | 0.959 |
| **Geomean ratio (17)** | | | **1.100** | | **1.022** |

## Remaining work and audit

Numeric-index getter annotations show much of its self time is inlined Number
pool boxing/conversion (runtime-perf ownership). Boxed Array stores and small-view
dispatch remain targets; fs_is_uint8array is ~0.28% of sampled guest work and
fs_uint8array_length_for ~0.05%, below the dominant access helpers. Reordered numeric-index dispatch was rejected: +0.01%
instructions and +128 native bytes. No broader architectural change is justified
by this lane alone. Final changed-path review found no added allocations/copies
or unbounded retention; fallback conversion repetition remains intentional.

An initial misplaced Rust filter ran unrelated ignored diagnostics, including a
Test262 source audit that failed on a missing fixture; stopped and reran exact
filters after `--`. A relative-cache RSS run included runtime compilation and was
discarded; valid RSS runs use absolute cache paths. Agent ownership check passes.
