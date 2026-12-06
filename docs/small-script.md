# Small-script lane: compact function metadata

Base: `b3df008a`, merging `test262/trunk` `c2a4eaae`. The branch also includes
pending `86bfa541`. The 1.2x first-execution goal remains unmet. This deliverable
reduces function-metadata allocation and instructions; real-script time gains
are mixed.

## Failed fault metric

The exact failed binaries from `e2428e94` were repeated twice, nine interleaved
runs on locked CPU 14. dom-shim faults C/main: 1,659/1,633 (+1.6%), then
1,720/1,690 (+1.8%), versus the original 1,714/1,621 (+5.7%).

Final gate-style build: `scripts/agent-cargo.sh rustc --release --example
tier0_prepare`, default features. Eleven interleaved runs, locked CPU 15,
against provided `tier0_prepare-main-c2a4eaae`:

| Source | Peak RSS KiB main/C | Median faults main/C |
| --- | ---: | ---: |
| print(0) | 31,636/31,660 | 1,575/1,579 |
| dom-shim.js | 32,584/32,580 | 1,660/1,668 (+0.5%) |
| base.js | 61,700/61,804 | 10,085/10,080 |
| typescript.js | 83,392/81,120 | 17,549/17,579 |

The original failure is unreproduced; the final release metric is below 5%.
All these RSS differences are below the host's ~3 MiB noise floor. Re-gate the
branch; no runner, gate, allocator policy or agent script was changed.

## Implementation and memory accounting

Reading a function's metadata previously forced a dictionary and Property
records. Keep that map compact using existing shared shapes, and define its
metadata without constructing temporary descriptor arguments. Initialize an
empty name only when no stored name exists. Named own reads use compact slots;
unknown names, reflection, shape limits and mutation keep the general path.
Constructor caches explicitly materialize before retaining live Property
records. Per-function values, prototype identity, receiver-sensitive getters,
attributes, ordering and realm handling retain their existing ownership.

No Function fields, roots or caches were added. Existing shape limits remain
32,768 layouts / 262,144 key words, with Store lifetime. The 1,000-prototype
control adds seven shared shapes / 32 key words, independent of instance count.
Its CLI GC occupied heap is 0.87 -> 0.80 MiB; guest resident bytes are
909,312 -> 843,776 (-64 KiB). Capacity stays 4 MiB. Neither run collects, so
occupied bytes include garbage: this is not a post-GC live census. Real inline
CLI controls stay around 0.53-0.55 MiB; whole-process RSS improvement is unproven.

Runtime Wasm: 1,561,363 -> 1,561,505 bytes (+142). Serialized native image:
9,551,336 -> 9,551,600 (+264); allocated native text stays 6,062,080 bytes.
CLI Rust text grows 2,880 bytes, BSS 1,216; data is unchanged. Unit format is
unchanged; runtime/ABI fingerprints invalidate the affected artifacts.

## Persistent-realm comparison

B/C/Q = merged branch before this change / final / vendored QuickJS-NG library.
Matched Offscript builds: opt-level 3 including dependencies and jawsm, thin LTO,
assertions off, `http-quickjs,test262-cache`, built with agent-cargo. Same inert
DOM/timers and regex setup outside windows. Three compile-only warmups, thirteen
alternating batches of 64, locked CPU 15 with its SMT sibling excluded from
builds/tests; no execution warmup. Temporary compile handles/results are freed
inside windows. First execution is measured after preparation in a fresh realm.
Medians in microseconds, B/C/Q in every cell:

| Source | Bytes | Prepare | Steady prepare+run | First prepare+run | First execution |
| --- | ---: | ---: | ---: | ---: | ---: |
| print.js | 10 | 8.5/8.6/0.8 | 9.3/9.3/1.2 | 18.1/17.8/4.2 | 8.8/8.5/3.0 |
| inline-2k.js | 1,997 | 67.0/66.8/29.7 | 81.6/81.0/31.7 | 98.5/97.1/32.9 | 31.5/32.0/4.0 |
| inline-5k.js | 4,727 | 132.6/132.8/68.2 | 152.5/154.4/73.0 | 172.6/173.7/79.1 | 46.3/46.9/10.7 |
| inline1.js | 116,974 | 953.9/942.4/1707.9 | 1091.1/1081.4/1702.3 | 1161.4/1141.7/1796.0 | 150.3/161.0/97.0 |
| spf.js | 38,482 | 1487.0/1483.8/2224.9 | 1658.7/1650.9/2311.4 | 2010.7/1979.0/2328.7 | 502.7/481.6/147.1 |
| scheduler.js | 8,197 | 348.8/350.2/399.0 | 408.2/410.2/414.6 | 577.2/586.2/476.6 | 210.5/214.1/52.8 |
| network.js | 14,351 | 548.5/547.4/769.4 | 634.5/634.8/765.3 | 856.6/844.3/843.7 | 289.7/284.8/84.2 |
| inline0-innertube_context.js | 2,082 | 36.4/36.5/23.4 | 42.0/42.1/25.2 | 62.3/61.2/26.7 | 21.8/21.3/3.3 |
| inline0-window.js | 101 | 11.5/11.4/1.8 | 12.5/12.4/2.1 | 23.9/23.8/2.9 | 11.0/11.0/0.9 |

CPU-14 repeats had substantial timing variation (including an inline1 first-run
increase absent from its counter repeat). CPU-15 confirms mixed timing effects.
Nine interleaved first-execution counter triples on CPU 14: scheduler
1,511,077 -> 1,509,138 instructions (-0.13%), network 1,643,010 -> 1,642,400
(-0.04%), SPF 3,171,965 -> 3,168,603 (-0.11%). Inline1 is 1,934,940 ->
1,940,072 (+0.27%); its counter-repeat time is 161.6 -> 151.2 us. These are
small effects, not evidence of a general startup-time improvement.

Targeted 1,000-function controls, nine interleaved triples, first execution:

| Work | Instructions B/C | Cycles B/C | Time us B/C/Q | Faults B/C |
| --- | ---: | ---: | ---: | ---: |
| Observe fresh prototypes | 12,483,929/11,974,869 (-4.1%) | 3,257,203/2,962,426 | 838.7/777.1/599.4 | 96/93 |
| Construct fresh functions | 27,532,519/26,369,068 (-4.2%) | 7,870,434/7,349,405 | 1846.9/1823.0/884.5 | 137/133 |

Earlier control repeats also saved 4.1%/4.2% instructions; constructor wall-time
savings varied from 1.3% to 6.4%. Keep instructions and guest occupancy as the
principal measured benefits.

## Large controls and next target

Release probe vs provided main: base preparation instructions main/C are
867,512,210/867,558,864 (CLI), 867,574,731/867,541,507 (Bowser); TypeScript
1,274,559,250/1,274,571,346 and 1,274,697,340/1,274,478,564. All within 0.02%.
Matched HTTP-profile before/after controls are within 0.03%. Their whole-process
RSS/fault changes are small; default release controls above match gate settings.
`vs-quickjs.py` final HTTP candidate/Q: page .173/.184 s, 66.8/35.1 MB,
11,696/8,681 faults. These are scoreboard results, not a causal patch comparison.

Prewarmed-bytecode, fresh-realm scheduler: B/C/Q = 119.7/116.6/52.5 us, eleven
processes on CPU 14. Translation removal alone leaves a 2.2x execution floor.
A 30-process warm-floor profile has 272 instruction samples: fs_declare_binding
21.3%, fs_read_function_at 11.0%, Wasm memory copy 9.9%, recipe loop 9.6%,
scalar call 6.6%, interpreter loop 6.2%. This is coarse leaf attribution.
Next: resolve declaration/copy caller paths, then evaluate bulk binding setup
using validated layouts with a correct fallback. More metadata work has little
absolute first-run benefit on these real scripts.

## Validation and evidence

- Final focused JS regressions: 4/4, both compiler variants, including the new
  function-compact-metadata case and function-inherited-lazy-properties.
- Final persistent-realm assertion script passes; new regression also passes Q.
- Test262 built-ins/Function/prototype and language/expressions/function:
  1,086/1,086 variants with optional optimization off, then 1,086/1,086 on.
  Reports: `20261108T115601.738881754Z`, `20261108T115625.710871600Z`.
- agents.py check and diff --check pass. An initial LTO regression-test build
  was terminated (143); the ordinary-profile focused rerun passed. No checkpoint
  gates, full corpora, full Test262 or push were run.

Gate the two Test262 directories above. Pending 86bfa541 still requires that
its unchecked deferred cache receive only admitted linked-program source.
Evidence under target/inline-session: measure-final15/, counters-final2.json,
counters-inline1-final.json, counters-{metadata,constructors}-final.json,
prewarmed-final2/, profile-warm-final/, memory-final.log,
rss-release-final.json, prepare-release-final/, vsq-compact-final/.
