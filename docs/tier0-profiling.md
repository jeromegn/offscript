# Profiling tier-0 JavaScript with perf

On Linux x86-64, set `FERROSCRIPT_TIER0_PROFILE_DIR` to an existing writable
directory before starting the process. The linked runtime includes a sample
token in each interpreter frame. Ferroscript's `runtime_config()` also enables
Wasmtime's perf map. An embedder using a custom Wasmtime configuration should
select `ProfilingStrategy::PerfMap` on its engine.

## Record and read a CLI profile

Run these commands from the repository root after building the CLI. Use a
separate directory for each recording and keep its catalog and perf map with
`perf.data`.

```sh
out=$(mktemp -d)
cat examples/tier0/profile-shim.js examples/tier0/profile-page.js > "$out/workload.js"

FERROSCRIPT_TIER0_PROFILE_DIR="$out" FERROSCRIPT_TIER_THRESHOLD=inf \
  perf record -e cpu-clock:u -F 499 --call-graph dwarf,16384 \
  -o "$out/perf.data" -- target/test262/ferroscript run --tiered "$out/workload.js"

python3 scripts/tier0-profile.py "$out/perf.data" "$out"/tier0-*.jsonl
```

The tool reads the user registers and stack captured by perf. It sums
`cpu-clock` sample periods for each function, so the numbers estimate user CPU
time. The helper column counts samples in descendants of the interpreter
frame, including the Wasm runtime helpers.
Intervals outside captured interpreter frames include startup, compilation,
and other code. Use a larger stack capture for deeper call chains, up to the
limit of your perf installation. At 499 Hz, a 16 KiB stack capture can write
about 8 MiB/s per busy thread. The `--perf-map` option reads a saved copy of
`/tmp/perf-PID.map`. The decoder was checked with perf 7.3. Use the
recording host's perf to read the file.

`inf` disables tier-up for supported bytecode bodies. Native fallback is
still possible. The offline walk stops at a named native JavaScript frame or
at the innermost interpreter frame, even if that interpreter frame has no
source. Runtime Wasm helpers have frame pointers, so the tool can charge their
samples to the calling JavaScript function. Native host code is covered when
the frame-pointer chain leads back to Wasm. A host call, a stack switch, or a
short stack capture can break that chain.

## Record a Browser runtime

Use the same environment setting and `embedding::link_page`. Register each
source and its URL with `script_sources::register_named(source, url)` before
running it. For interpreter-only execution, set
`LazyOptions::tier_threshold` to `Some(u32::MAX)`. The Browser example
installs two independently compiled script units in one Store. Its shim and
page use separate URLs, and the page calls both leaf functions.

```sh
FERROSCRIPT_AGENT_BUILD_MEMORY_MAX=20G \
  scripts/agent-cargo.sh build --example tier0_profile_browser
out=$(mktemp -d)
FERROSCRIPT_TIER0_PROFILE_DIR="$out" \
  perf record -e cpu-clock:u -F 499 --call-graph dwarf,16384 \
  -o "$out/perf.data" -- target/test262/examples/tier0_profile_browser
python3 scripts/tier0-profile.py "$out/perf.data" "$out"/tier0-*.jsonl
```

Both examples run comparable loops in `shimWork`, `pageWork`, and
`pageMain` with 4, 8, and 16 million iterations. Exclusive attribution should
show roughly 1:2:4, even though the first two functions run inside
`pageMain`. Each loop calls `String.prototype.charCodeAt` to exercise helper
attribution.

## What the runtime exposes

The dispatch loop takes a linear-memory bytecode PC and function record
as Wasm locals. Cranelift may keep them in registers or spill them, depending
on the instruction and the build. The mutable Wasm `current_function` global
holds a GC reference. [Tiered execution](tiered-execution.md),
[Interpreter dispatch state](interpreter-pc-register.md).

Error stacks use a side array in linear memory that
already records the size, source descriptor, bytecode record, and active
call-site PC of a register window. The error-stack code joins those entries
to a Wasmtime backtrace, then resolves source descriptors through
`script_sources`. Its bytecode-to-source table covers recorded call sites.
[Error stacks](error-stack.md).

Wasmtime's perf map provides native address ranges and Wasm names.
Cranelift preserves frame pointers for Wasmtime's own unwinder. The live
Wasm locals and linear memory are outside the scope of the perf map. The
profiling runtime adds one incoming `i64` argument to `fs_tier0_loop`. With
this release's x86-64 Cranelift Wasm calling convention, it is at `RBP + 80`
after the frame prologue. The 16-byte frame header and eight existing
8-byte stack arguments precede it. Bits 63–32 are `0x46535430`, and bits
31–0 are the catalog ID. A zero argument or ID selects the
`interpreter without source` row. A nested call gets its own argument,
and the native frame lifetime handles unwinding.
The kernel captures the stack and registers. The tool walks them offline,
including after the profiled process exits.

The catalog is `tier0-PID.jsonl`. Each row records its ID, the script's hash
and UTF-16 length, the function's UTF-16 start offset, the URL or path and the
function name when available, and the one-based line and UTF-16 column.
The location is the function start. It stays valid throughout dispatch, even
as the compiler moves the bytecode PC between registers and spill slots.
Descriptorless script/eval roots appear in the `interpreter without source`
row. The catalog uses the same name and text lookup as error stacks.
Identical script text has a shared identity and one set of labels. The
owner-only file contains source metadata. Names are captured when the
function is first registered.

## Cost

The profiling switch is read when the runtime is configured and participates
in the runtime and unit cache identities. Turn it off by leaving
`FERROSCRIPT_TIER0_PROFILE_DIR` unset. With profiling off, the generated
interpreter has its original signature and calling path.

With profiling on, a call or resumption reads the descriptor, checks a small
cache, and passes one extra stack argument. The calling convention rounds
the added argument space to 16 bytes. A cache miss crosses into Rust.
Each newly seen source key incurs one source lookup and one catalog append.
The process catalog retains one file handle and at most 65,536 IDs. The
guest cache adds one 64 KiB page per runtime instance, of which only 48 KiB
can be touched.
Its entries are numeric keys and tokens. The normal source registry may
materialize line indexes and decoded text on the first lookup. The decoder
allocates its tables in the offline process.

## Measurements

Compared with `500fd353` using the test262-profile CLI, on CPU 2 of the
shared Ryzen 9 7950X host. Each microbenchmark ran 30 million iterations
with `--tiered` and `FERROSCRIPT_TIER_THRESHOLD=inf`. Numbers are medians
from five alternating passes with warmed caches and the equivalent
zero-iteration run subtracted. The call benchmark assigns the return value
of a trivial identity function each iteration.

| Workload | Reference instructions/iteration | Profiling off | Profiling on |
| --- | ---: | ---: | ---: |
| Empty loop | 460.000 | 460.000 | 460.000 |
| Loop with one interpreted call | 1507.473 | 1507.473 | 1569.473 |

The switch adds 62 instructions per call on this workload (+4.1% including
the loop). The lowest observed CPU times for the call loop were 68.1 ns
off and 69.0 ns on per iteration. Host load made repeat timings vary much
more than the instruction counts, so those times are indicative.
The off-mode shared Script runtime's Wasm and native `.text` matched the
reference byte for byte. The on build added 347 bytes of Wasm and 4 KiB
to the padded native `.text` section. The CLI executable includes the
profiling support in either mode. Its file sections grew by 14,016 bytes
of `.text` and 1,792 bytes of `.rodata`.

| Function | CLI CPU ms (helper ms) | Browser CPU ms (helper ms) |
| --- | ---: | ---: |
| `shimWork` | 315 (144) | 307 (170) |
| `pageWork` | 635 (303) | 623 (289) |
| `pageMain` | 1347 (627) | 1421 (713) |

The Browser catalog resolved `shimWork` at
`https://embedder.example/shim.js:1:1`, `pageWork` at
`https://page.example/main.js:1:1`, and `pageMain` at
`https://page.example/main.js:9:1`. Both recordings passed the workload's
result check and counted the nested functions exclusively.

The profiling-off gate against `500fd353` produced byte-identical Wasm
for all six Zoo workloads and the minimal program. The largest absolute
change in runtime instructions was 0.0027%, and the lowest score change
was Splay at −2.5%. RayTrace compile CPU time was the only missed gate row
at +16.4%, with compile instructions up 0.2%. In nine further alternating
RayTrace compiles using the gate's measurement routine, the candidate's
best and median CPU times were 0.417 s and 0.442 s. The reference's were
0.422 s and 0.452 s. The repeated compiles produced the same Wasm and the
compile instruction difference stayed at +0.2%.

The JavaScript, library, and CLI checks passed 906, 702, and 29 tests,
respectively. The agent worktree check passed.
