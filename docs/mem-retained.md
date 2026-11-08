# Retained-memory lane: allocator attribution, no production change

Baseline: `c2a4eaae`, after the required merge of `test262/trunk`.
This session rejects an idle-cleanup experiment. No runtime, cache format,
allocator policy, optional-engine lifetime or entry-template lifetime changes
are handed off. The print floor and peak-memory targets remain unmet.

## Attribution

Release-equivalent Bowser probes use the default embedding/system allocator,
one compiler thread, warm fixed-runtime caches, and unchanged probe sources.
Builds use `scripts/agent-cargo.sh` with release-equivalent test262 profile
settings. Scratch and receipts are in `target/private-current/`.
LD_PRELOAD observers record `mallinfo2`, usable malloc size histograms, and
`/proc/self/smaps` at output, after three seconds idle, and after teardown.
Profiling is separate from timing/counter measurements. Allocator-accounting
bytes describe logical capacity; they must not be added to physical dirty pages.

Representative control, physical private dirty in KiB:

| Owner | print output | print after teardown/idle | base after teardown/idle |
| --- | ---: | ---: | ---: |
| Principal malloc arena | 1,872 | 1,012 | 5,352 |
| Guest Wasm memory | 460 | 0 | 0 |
| Executable private pages | 672 | 672 | 672 |
| Other mappings | 436 | 340 | 340 |
| Total | 3,440 | 2,024 | 6,364 |
| Owned runtime image | 0 | 0 | 0 |

At print output, usable live malloc is 1,804,696 bytes; glibc reports 273,328
bytes free inside its arenas. After print teardown these are 621,592 live and
1,431,024 free. After base teardown they are 621,432 live and 16,029,424 free;
the latter is allocator address-space capacity, only partly physically resident.
An additional `malloc_trim(0)` releases no more pages in these runs.
The owned runtime image is already absent: the probe uses RuntimePreparation.

A separate allocation-address/backtrace capture after base teardown finds
about 622 KB live: manifest 368 KB, native type registry 99 KB, native module
metadata 81 KB, runtime-name index 48 KB, other host/Wasmtime 26 KB. Allocated
ranges intersect about 836 KiB of pages, versus 7,564 KiB dirty in that malloc
arena under this more intrusive observer. Instrumentation changes placement;
this is evidence of excess allocator residency, not a clean-run savings claim.

Startup phase snapshots reach 3,440 KiB private dirty at 32,356 KiB RSS. At
that checkpoint, usable malloc live/maximum-so-far is 1,791,424 / 1,794,336
bytes. Largest live usable-size buckets: seven 32–64 KiB blocks total 357,048
bytes; 3,956 64–128 byte blocks total 314,672 bytes.
The difference between peak RSS and exit RSS is therefore not all
private startup heap. These checkpoints do not exclude short-lived direct
mappings between snapshots. The malloc histogram and each phase's smaps are
in `before-startup/`; compilation is excluded from these runtime numbers.

## Causal diagnostic and rejected implementation

On the previous session's release-equivalent control, disabling glibc tcache
for the whole process produces this single-pair diagnostic (KiB private dirty):

| Workload/checkpoint | Default | tcache disabled |
| --- | ---: | ---: |
| print output | 3,440 | 3,396 |
| print teardown/idle | 2,028 | 1,964 |
| base output | 32,676 | 33,280 |
| base teardown/idle | 5,508 | 1,876 |

Live malloc after teardown remains about 0.62 MB. Setting a 128 KiB mmap
threshold instead yields 1,952 KiB after base teardown, but also changes the
whole-process allocation policy. Neither diagnostic is a default library fix.
They alter allocation placement as well as cached capacity. In particular,
disabling tcache does not establish which thread or owner causes retention.
No CPU-neutrality claim is made for either environment override.

The rejected implementation detached expired Scratch batches under the
registry lock, freed them on one disposable cleanup thread per idle batch,
joined it, then trimmed. New compiler leases used replacement pools immediately.
The hypothesis was that exiting the freeing thread would flush small cached
frees that prevented coalescing. Three matched release-equivalent pairs on
locked CPU 15 did not support this change:

| Metric, base teardown/idle | Control | Cleanup thread |
| --- | ---: | ---: |
| Private dirty, runs 1/2/3 KiB | 6,364 / 6,388 / 5,180 | 6,864 / 6,404 / 5,916 |
| Median KiB | 6,364 | 6,404 |

Print teardown/idle medians were 2,028 / 2,040 KiB. Preparation output and its
large live tables also stayed effectively unchanged. A second manual trim did
not improve either side. The change and its new unit test were removed;
`src/preparation_memory.rs` is identical to the merged baseline. The discarded
experiment passed all 17 focused preparation-memory tests, including ownership,
alignment, cross-thread drops, bounded capacity, and actual background expiry.

## Measurements and handoff

Final measurements use the unchanged control binary, not the rejected build.
The locked CPU 15 run invokes tools/rss-measure.py, tier0/prepare-measure.py
(instructions and cycles), and tools/vs-quickjs.py. Main comparisons use
`/data/ferro-agents/probes/tier0_prepare-main`; the QuickJS page uses the matched
control CLI. Results are in `final-rss*`, `final-prep*`, and `final-vsq*`.

Seven-run QuickJS comparison (wall medians; least peak MiB):

| Workload | Ferro / QuickJS seconds | Ferro / QuickJS peak MiB |
| --- | ---: | ---: |
| print(0) | .013 / .002 | 29.7 / 3.5 |
| base preparation | .133 / .165 | 58.7 / 34.9 |
| TypeScript preparation | .215 / .245 | 81.3 / 66.2 |
| CLI page | .171 / .184 | 65.1 / 35.1 |

The separate three-run RSS comparison against the provided main probe is
reference/control KiB: print 29,520/29,348; base 60,384/59,636; TS 83,184/82,340.
Five-run Bowser instruction medians are main/control: base 867.51/884.82 M;
TS 1,274.52/1,301.75 M. These compare existing binaries with the merged trunk
build, not an effect of this documentation change. No memory or CPU win is
claimed. Small RSS differences are below the host's stated noise floor.

No new Test262 selection is needed for this documentation-only handoff. For
continuing source-lifetime coverage, select
`built-ins/Function/prototype/toString`; the prior source-release work covered
that directory at both ordinary and optimized settings. No checkpoint gates,
full corpora or full Test262 were run. `scripts/agents.py check --path .` and
`git diff --check` both pass for this handoff.

Next step: attribute allocator chunk boundaries and free-bin placement around
long-lived startup metadata, comparing default/tcache-disabled allocation
addresses. An allocator change should isolate burst preparation storage from
long-lived metadata while preserving pool ownership and avoiding output copies.
The measured excess residency justifies investigating this larger boundary;
the failed cleanup-thread experiment does not justify changing worker lifetime.
Do not repeat trim-only or owned-runtime-image changes, and do not release
optional engines or entry templates. Require a measured default-path win and
CPU-neutrality for savings below 1 MiB before retaining another implementation.
