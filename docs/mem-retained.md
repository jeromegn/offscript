# Owned source transfer and remaining fault sites

Branch: `agent/mem-retained`; parent `541552f9` (direct lazy metadata encoding).
This session removes the CLI's large source snapshot copy. Full attribution:
[fault-sites.md](fault-sites.md). No unit format or cache identity changed.

## Cost and ownership

The CLI already owns the file's String, but previously registered that buffer
and copied it again into LazyScriptSnapshot. The page copies 2,668,373 bytes
once per cold preparation. Program descriptors can already share a compact,
source-only snapshot request with the bounded reflection registry.

`run_lazy_program_owned_with_reclaimers` transfers large tier-0 inputs into that
snapshot. A cached visit registers the shared request before descriptor decode;
a rejected cache entry reuses the same snapshot for compilation. Borrowed APIs
keep their copy-on-preparation behavior. Native-only and <64 KiB inputs retain
the original registration/startup allocation order: small snapshots cannot use
the existing request-sharing policy, and an initial small-script cycle check
motivated this guard.

The existing 64 MiB registry limit, request-capacity accounting and oversized
capacity fallback remain in force. No queue, pool or new cache is introduced.
The snapshot's immutable request is retained only through source owners; its
LazyOptions and serialization scratch are not retained with the source.

## Measurements

Release CLI, default jemalloc, CPU 10, one compiler/Rayon thread, quick units.
Five alternating before/final pairs; fixed runtime/engine caches warm, script
units cold. Fixture matches e2e.py's concatenated dom-shim/base/check page.
Exact stdout was checked. Direct-child wait4 medians (KiB and milliseconds):

| Workload | Process minor faults | Peak RSS | User | Sys |
| --- | ---: | ---: | ---: | ---: |
| print(0), before -> final | 1,564 -> 1,565 | 18,168 -> 18,588 | 3.019 -> 4.157 | 5.972 -> 4.151 |
| page, before -> final | 21,010 -> 19,981 | 78,004 -> 74,660 | 135.690 -> 138.670 | 54.818 -> 53.435 |

Page faults fall 4.90%; peak RSS falls 4.29%. Earlier independent three-pair
runs on CPUs 10 and 11 also reduced page faults by roughly 1,000 and RSS by
3.5–3.9 MiB. Sys/user timing is noisy; no runtime speedup is established.
Separate perf-stat medians from the final five pairs:

| Workload | User page faults | Instructions | User cycles |
| --- | ---: | ---: | ---: |
| print(0), before -> final | 1,546 -> 1,550 | 46,022,889 -> 46,085,144 | 19,199,691 -> 19,135,537 |
| page, before -> final | 20,359 -> 19,313 | 1,169,136,624 -> 1,166,815,540 | 716,772,881 -> 726,053,222 |

Page cycles +1.29%, instructions -0.20%; print cycles -0.33%, instructions
+0.14%. ELF bytes: 88,903,560 -> 88,933,632. The probe's borrowed source
path is unchanged: no base.js preparation
window/process improvement is claimed. Bare base.js cannot execute without its
DOM shim; the page supplies it.

Evidence: `target/fault-next/final-cli.json`, `measure-final.log`, retained
`cli-before`/`cli-final` binaries and fixture files. Prior noisy/unguarded runs
are retained separately, not mixed into these medians. Redundant per-sample
runtime caches were deleted to recover disk space; seeds and results remain.

The paired LD_PRELOAD copy diagnostic (`copies2-{before,owned}.tsv`) confirms
one 2,668,373-byte/652-fault source copy -> none. Diagnostic totals are not
performance numbers: the interposer changes allocator reuse. Guest data still
copies 4,459,228 bytes (1,089 diagnostic faults); final metadata still copies
that payload plus 931,698 descriptor bytes (another 1,089 + 228). These explain
remaining work, not the full process delta.

## Validation and next step

The owned-source Rust regression checks original-buffer identity while retaining
the prepared program (safe against unrelated registry eviction), independent
realm execution, cached restore, Unicode reflection, threshold 2 promotion and
threshold inf interpretation, plus native-only fallback. Existing four source
ownership/metadata tests cover oversized capacity, error pin cleanup and exact
legacy metadata bytes. Borrowed standalone shell checks cover the existing API.
All seven focused Rust tests passed, as did `git diff --check` and
`scripts/agents.py check --path .`.
No Test262 semantics changed; lane-check selections:
`built-ins/Function/prototype/toString`, `language/function-code`.

An early test invocation put its filter before `--` and unintentionally started
the full library suite; it was stopped. Its interrupted incremental artifacts
caused a linker failure; the affected local incremental directory was removed
and focused rebuilds passed. No full suite result is claimed.

Next local candidate: stream final lazy cache metadata to the atomic cache
writer, avoiding its final multi-megabyte serialization buffer while preserving
the embedding Vec API. The trace directly supports its copy cost. Eliminating
the guest copy instead needs mapping/ownership changes and must preserve
per-realm relocation, mutation and isolation. GC first touches and ELF startup
remain. Compiler pooling, gates, adapters and agent scripts were not changed.
