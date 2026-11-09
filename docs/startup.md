# Startup: defer builtin names

The shared-Engine Bowser probe improves **13.713M -> 10.510M instructions per
empty page (-23.4%)**, retaining all Stores. Anonymous memory improves
766.7 -> 759.4 KiB/page (-7.3 KiB). CLI configuration improves
9.785M -> 7.677M instructions (-21.5%). Constructors themselves remain eager.

## Change and ownership

`fs_named_builtin` previously searched the immutable name table and allocated a
32-byte StaticString for every builtin. Keep a small runtime-name offset as an
i31 in the existing Function.properties slot. Resolve and retain the string on
first name observation, native toString, or property-map materialization. The
optimized lookup uses the existing stably sorted table, with lower-bound search
preserving the first match at duplicate offsets. Unoptimized runtimes retain
the linear implementation. Missing offsets retain the previous fallback.

Offsets above the signed-i31 range and linked-unit names resolve immediately:
a unit's active name table can change before reflection. Runtime/whole-module
names have stable lifetime. Null is explicitly excluded from the nullable-i31
type test. Property descriptors, order, mutation, deletion, names of ordinary
functions and native-source formatting retain their existing general paths.
No Function fields, globals, roots or caches are added; first-read strings live
with their function/map. There is no new queue or retained host bookkeeping.

## Measurement

Local baseline: HEAD `524d03db`, before this patch; saved release CLI under
`target/startup/ferroscript-before`. Main probe resolves to `7f7a0309` and is
older than this branch. Both controls are reported to distinguish inherited
improvements. Builds use `scripts/agent-cargo.sh rustc --release`: the wrapper's
`build` command injects test262 profile arguments incompatible with --release.
No wrapper, gate, runner or adapter was changed.

Runtime distributions were precompiled **untimed** for each build/configuration.
Cold means fresh script/unit cache with a ready runtime; warm also caches the
unit's native code. Counter runs use CPU 20 (Zoo 21/22), no quiet-core lock.
Wall-time runs use CPU 15 under its prescribed flock, seven repetitions, on this
shared host. Wall times below are medians; cold wall time did not improve.

`examples/startup_instances.rs` loads one Engine/runtime/unit before the perf
window, creates 101 Stores, runs an empty script in each and retains them until
counters stop. Three runs/configuration; acknowledged FIFO counters exclude
loading, compilation and teardown. Baseline and candidate trusted native runtime
fixtures run in the **same probe binary**, with their corresponding empty units.
Its `fixture` receipt verifies artifact selection. Native and JS initialization
can be split diagnostically through the exports called by fs_runtime_start;
these category modes omit the empty script's finish/poll work.

| Cost/page, M instructions | CLI before/after | Bowser before/after |
| --- | ---: | ---: |
| Create Store, instantiate/link, enable dynamic compiler | 2.649 / 2.649 | 2.642 / 2.641 |
| Guest startup and empty script | 7.138 / 5.030 | 11.074 / 7.870 |
| Native install_globals, diagnostic | 2.021 / 0.721 | 2.939 / 0.938 |
| JS prelude/intrinsics, diagnostic | 5.118 / 4.312 | 8.133 / 6.933 |
| Complete creation + execution | 9.785 / 7.677 | 13.713 / 10.510 |
| Anonymous KiB | 769.5 / 761.5 | 766.7 / 759.4 |
| Minor faults | 203.1 / 201.1 | 202.4 / 200.6 |

The CLI's separate (51 pages minus 1)/50 slope, including teardown, confirms
9.821M -> 7.713M instructions; main is 9.840M. Its rounded resident census is
0.758 -> 0.748 MiB/page. The isolated retained-Store figures above are preferred.

| Whole process | Main | Local before | Candidate |
| --- | ---: | ---: | ---: |
| Cold instructions, M | 97.385 | 97.768 | 95.672 |
| Warm instructions, M | 26.423 | 26.406 | 24.293 |
| Cold wall, ms | 19.92 | 19.66 | 20.03 |
| Warm wall, ms | 6.35 | 6.74 | 6.09 |
| Cold peak RSS, MiB | 40.31 | 38.82 | 45.08 |
| Warm peak RSS, MiB | 16.43 | 16.44 | 20.91 |
| Cold faults | 2853 | 2865 | 2842 |
| Warm faults | 1166 | 1179 | 1146 |

The raw RSS increase is real in these runs, but file-backed: smaps shows the
candidate runtime text with 6 MiB FilePmdMapped, versus zero for the control.
Runtime-file RSS is 3,996 -> 8,316 KiB; text mappings are the same size. Warm
process anonymous residency stays about 3.3 MiB. This is **not a process RSS
reduction**; file-backed huge-page population must be controlled in follow-ups.

CLI guest occupied heap is 479,232 -> 471,040 bytes (-8 KiB), without collection;
this includes garbage, not a post-GC live census. Heap capacity stays 4 MiB.
The runtime keeps 1,469 globals and six exported tables / 4,307 elements. The
patch adds one helper; runtime Wasm is 1,575,570 -> 1,575,732 bytes (+162), native
image 12,294,048 -> 12,294,280 (+232). Native text stays 0x835000 bytes. This
small allocation saving does not remove the bulk of the private per-page floor.

## Profiles and remaining work

`perf record -e instructions:u -c 5000000 -m 64 --user-callchains
--call-graph dwarf,8192`: 201 retained pages and 40 fresh-cache process execs.
Native cwasm ELF symbols provide named Wasm frames directly, avoiding PerfMap's
fixed registration overhead. Final evidence uses the *-native recordings.

In the retained-page baseline, builtin-name scanning is 13.8% of leaf samples;
function-reference/location helpers appear in 21.1%, compiled module_start
(global/table initialization) in 6.5%, and guest runtime-start in 72.4%.
Named category roots include binary families 3.3%, Atomics 4.0%, Math 0.3%,
Temporal 2.8%, RegExp 1.0%, Intl 0.3%, dynamic/eval 1.0%, JS installer 7.0%.
These are coarse, overlapping stack
attributions, not additive complete category totals; the phase counters above
provide exact native/JS installation totals. Wasmtime already defaults to lazy
funcref tables. Repeated metadata resolution remains the next instance target.
Linear memory remains 448 KiB virtual / about 296 KiB resident per first page,
including its file-backed image; neither its image nor globals were changed.

Cold-process profiles have 735 guest-process samples: allocation/copy leaf
families about 10.7%, compiler baseline construction 6.4%, hashes 5.4%, and
deserialization 5.4%. Source-unit construction and Cranelift unit compilation
remain substantial even with the runtime prepared. No argument-parser sample
was separately attributable; this is a sampling limit, not zero cost. Runtime
compilation is absent. Empty input provides no evidence for large-input hashing
changes. Existing RELR and host layout are already enabled; loader statistics
on locked CPU 15 report 0.772M relocation cycles / 1.045M total loader cycles.
These loader-reported figures are separate from perf's user instruction counts.

## Correctness and reproduction

Focused whole-module regressions: 10/10 across default and unoptimized options,
including the new builtin-startup-names case (native source before reflection,
name/arity, own-key order, descriptors, rename/delete, empty and Unicode names).
Final linked tier-0 encode-checked corpus: threshold 2, four selected cases
across both variants, 88 interpreter entries / 10 compilations, zero failures.
Final whole-module rerun also passes 10/10. Repository policy check and
diff --check pass. An additional redundant name-table test was cancelled while
waiting for a shared test slot; the linked corpus is a passing Rust unit test.
No Test262 was run. Zoo's six exact fixed-iteration drivers, with primed runtime
and native unit caches, are within -0.008%..+0.004% of the local control. Versus
main: raytrace -1.58%, richards -18.32%, navier -1.90%, deltablue -10.68%,
splay -5.65%, crypto -1.81%; most of those changes predate this patch.

Reproduce with bench/startup/{measure,instances,zoo}.py and fresh --out folders.
`measure.py` takes --binary and --runtime; add --wall only under the quiet-core
lock. `instances.py` takes --probe, --runtime and --config cli|bowser. For causal
fixtures set STARTUP_RUNTIME to the package index's native runtime image and
STARTUP_UNIT to an empty Wasm unit compiled by the matching baseline CLI.
Artifacts and full receipts are under target/startup/: final-counters/,
*-wall/, instances2-*/, zoo-{final,causal}/, *-smaps/, and main-*-native.data.

Execution note: an accidentally unfiltered local library run was stopped.
That cleanup also signalled two matching queued wrappers before their working
directories were verified; their ownership was not established.
