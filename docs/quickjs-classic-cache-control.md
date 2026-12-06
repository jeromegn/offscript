# Supplementary QuickJS-ng classic bytecode control

The corrected source is prepared but has **not yet been rebuilt or functionally
validated**. An initial probe exposed and corrected a shell-mode assumption;
the failed run remains preserved below. This is not a measured result or a
replacement for the stock source-per-process QJS rows. The primary v3 normalization and batch screen
come first. No new core source, compiler flag or engine build is downloaded.

## API and semantics

The pinned 0.16.2 API supports classic global bytecode directly:

1. Create the same runtime/custom context and helpers as stock qjs.c.
2. Compile original source bytes with
   `JS_EVAL_TYPE_GLOBAL | JS_EVAL_FLAG_COMPILE_ONLY`.
3. Require `JS_TAG_FUNCTION_BYTECODE`; reject module bytecode explicitly.
4. Serialize using `JS_WriteObject` with `JS_WRITE_OBJ_BYTECODE` and reference
   support. Do not set STRIP_SOURCE/STRIP_DEBUG; reflection and filenames matter.
5. In a fresh process, use `JS_ReadObject` with matching bytecode/reference
   flags, require a function-bytecode value again, then `JS_EvalFunction`.
6. Drain jobs and destroy handlers/context/runtime exactly as stock qjs.c.

These APIs and flags are in the pinned quickjs.h. EvalFunction consumes its
input; only its returned value is freed afterward. ReadObject's ordinary copy
mode owns decoded data, allowing the input byte buffer to be freed before
execution. Do not use the obsolete/broken ROM_DATA option. Bytecode is trusted,
private, hash-pinned output of the same frozen compiler/core build.

Stock `qjs -c` is unsuitable: standalone.js compiles with `compile_module:true`
and later requires a module value. A `.js` suffix does not make that workflow
classic. The loader never silently falls back to source execution.

## Context parity

`bench/milestones/qjs-classic-control.c` includes the pinned stock `qjs.c`
with its main function renamed, so it reuses the exact custom context and
utilities. Its small entry function selects the three operations; quickjs.c,
quickjs.h, regexp, Unicode, dtoa and libc sources remain unpatched. It retains:

- JS_NewRuntime and JS_NewContext, default stack/memory settings;
- worker-context callback, std handler setup and qjs:std/os/bjson registration;
- gc, navigator prototype/userAgent, argv0/execArgv and scriptArgs helpers;
- module loader/check-attributes and promise rejection tracker;
- stdout print/fflush, js_std_loop, error reporting and complete cleanup.

Do not remove the non-writable stock navigator to make cached QJS faster. The
same v3 JavaScript normalizer handles it in every engine. Pass the original
source filename to compilation and the program's scriptArgs even when loading
a separate cache path. Cache transport arguments must not become program data.

Use the frozen Clang21.1.8 and standard O2/GNU_SOURCE/QJS_BUILD_LIBC flags and
lm/pthread/dl links. Keep the standard generated REPL/standalone data in the
link for a close source-shell parity control. Source hashes, compiler version,
flags, linked library identities, helper code and executable SHA are frozen by
the integrator before any normal measurement.

## Three separate operations

The helper has a source-evaluation mode, preparation mode and classic-bytecode
loading mode. Its source mode provides a parity control against
the frozen stock QJS CLI, identifying entry/setup differences rather than
attributing them to bytecode caching.

Preparation compiles only: no first-JS/milestone/RESULT output is allowed. Record
whole preparation instructions, user/system CPU, wall, HWM, source bytes and
cache bytes separately. Hash-pin the exact source, original filename, core/tree,
flags and helper build. Preserve source/debug data; if this costs disk/RSS,
report it instead of silently stripping observable information.

The first supplementary variant can be explicitly named **known classic
bytecode artifact**. Its immutable source and payload hashes are checked by the
controller before launch, just as fixture immutability is checked for all rows.
The engine loads the prepared artifact without reopening source. This is an
explicit artifact-distribution workflow, not a claim of automatic source-cache
invalidation equivalent to Offscript's source-based CLI. If a matched source-keyed
cache control is needed, add a separately labeled variant that includes source
read plus an efficient pinned SHA256 validation inside the measured chain.
Do not use a slow ad-hoc scalar hash or an extra Python process to bias QJS.
Do not hide the validation-policy distinction or subtract its time afterward.

The loader emits a proof line only after ReadObject succeeds, reporting classic
validation, payload bytes, original-source identity and
`top_level_source_compiles: 0`. The source mode reports one top-level compile
after successful evaluation; bytecode proof follows successful decoding/tag
validation and precedes execution. Both proof writes remain measured. A proof
line alone does not mean guest execution succeeded: exit status and the normal
workload results must also pass. These counters do not deny
ordinary dynamic eval inside the user program, whose cost remains measured.

## Acceptance and measurement

Unmeasured functional checks must cover first statement top-level this,
var/global binding visibility/descriptors, function name/length/toString, source
filenames in errors, Promise job drain, v3 fixture graph/fingerprint, and every
workload milestone/digest. Mutation/corruption must reject the cache rather than
execute stale or silently recompiled code. Serialized bytecode/header lengths
must be bounded; free preparation/temporary buffers promptly.

Normal runs require a root-coordinated quiet window, the existing common
exec-stamp/rsswrap/perf chain, same programs and three interleaved repetitions.
Report source-shell parity, known bytecode artifact and any source-validated
variant as distinct rows alongside Offscript eager/quick/full. Cache preparation is
not charged again per hit but remains visible for amortization/first-use costs.
OS caches are not flushed. Keep peak RSS, temporary decode buffers, persistent
cache footprint and program-live data separate.

The source consists of the C entry tool, a metadata controller and an acceptance
fixture under `bench/milestones/`. The controller never compiles or executes an
engine. Its build-planning operation queries the compiler version; build
sealing queries the dynamic loader with `ldd`. Those operations also wait until
the integrator closes the quiet window. Preparation is frontend/serialization
work, not native JIT compilation; its actual time, memory and cache size are
unknown until measured. No cached advantage is claimed.

## Private artifact format and ownership

The C helper accepts only the pinned 0.16.2 headers. Its generated build identity
binds the full pinned source-file hashes, helper/controller hashes, compiler
path/hash/version, O2 flags and link options. Build sealing additionally pins
the executable and every resolved shared library and requires the same library
identities as stock QJS. This is supplementary shell code; the primary binary
remains the unmodified stock source CLI, SHA256
`fdad083813a5c57dacc58f4ec3e82daeec8d3a5619965b5bb508e2dc2f7ef3be`.
The pinned vendor Git tree is `be7aaa16bbe96f785db3d92980817d71594343e0`.

The wrapper is a fixed 160-byte little-endian header, original filename bytes,
and the QuickJS payload. Header fields are magic `QJSCBC1\0`, version u32=1,
filename length u32, source length u64, payload length u64, 64 lowercase ASCII
hex source-SHA256 bytes, and 64 ASCII hex build-identity bytes. The filename is
1–4096 bytes; source is at most 64 MiB; payload is 1–256 MiB. The payload limit
is checked before allocating its read buffer. Source preparation inputs are
bounded by controller preflight; the stock source loader is retained and its
returned length is checked again. There is no automatic eviction because this
is explicit artifact preparation into new paths, not an accumulating cache.
The campaign owns and removes its bounded set of artifacts.

Artifact output is exclusive-create mode 0600, flushed with fsync, and never
overwrites an existing file. Failed writes remove only that invocation's newly
created output. The controller publishes a manifest only after a zero-exit,
stdout-empty preparation, exact proof, unchanged source/build identities and
full artifact/payload SHA validation. An abandoned partial output has no sealed
manifest and must not be loaded. Controller output directories must be owned
and mode 0700. The loader checks regular-file ownership, private mode, exact
size, wrapper/build/source/filename identity and the decoded classic tag; it
rejects symlinks and modules. There is no fallback or source reopen on a hit.

**QuickJS bytecode is trusted input, not a hardened interchange format.**
The required controller preflight rejects any payload or metadata mutation by
full SHA before the engine sees it. Helper wrapper/tag checks do not make
arbitrary malformed bytecode safe. The known-artifact policy intentionally
performs full SHA outside the per-process clocks, like campaign fixture
immutability checks. The helper contains no scalar hash implementation or
extra measured Python launch. `verify-known` takes the expected source SHA and
original filename from the separate frozen input manifest, not from the
artifact itself. The campaign still checks that its source fixtures have not
changed; known-artifact execution itself need not have source files available.

The read buffer is freed before EvalFunction because ReadObject uses copy mode.
Source bytes are freed after compilation/evaluation; preparation frees the
compiled value immediately after serialization and frees the serialized buffer
after publication. EvalFunction consumes its input exactly once. Stock handler
cleanup and context/runtime destruction are retained. Argument pointers are
compacted in the original process-lifetime argv storage, with no new heap
array: stock workers are detached and may still read qjs__argv during main
runtime teardown. Their callback never observes freed argument storage.

## Integrator build and preparation commands

**Do not run these during a quiet measurement window.** No validated executable or artifact exists for this corrected source checkpoint.
The initial helper build and failed stock-mode probe remain preserved. Run from this
worktree and choose a new private external directory. Do not use the existing
`build-quickjs-ng.sh`, which would run an engine probe after compilation.

```sh
python3 bench/milestones/qjs-classic-control.py plan-build \
  --stock-provenance /data/ferro-agents/lazy-advantage-20261031/toolchain/quickjs-ng-frozen.json \
  --compiler /absolute/path/to/the/frozen/clang-21.1.8/cc \
  --directory /private/external/qjs-classic-build
```

The controller verifies every pinned vendor file and emits `build-plan.json`
with exact `cwd`, command array and shell-quoted command. The compiler path is
supplied by the integrator and its version must equal the frozen campaign.
Execute that emitted command only after the integrator authorizes the build.
Its effective command, from `vendor/rquickjs-sys/quickjs`, is:

```sh
/absolute/pinned/cc -O2 -D_GNU_SOURCE -DQJS_BUILD_LIBC -I. -w \
  -I/private/external/qjs-classic-build \
  -o /private/external/qjs-classic-build/qjs-classic-control \
  gen/repl.c gen/standalone.c \
  /absolute/worktree/bench/milestones/qjs-classic-control.c \
  dtoa.c libregexp.c libunicode.c quickjs.c quickjs-libc.c -lm -lpthread -ldl
```

This substitutes the entry translation unit only. The extra include directory
contains the generated build-identity header; optimization/core flags and
standard generated data match stock. Then seal source, binary and link identity:

```sh
python3 bench/milestones/qjs-classic-control.py seal-build \
  --plan /private/external/qjs-classic-build/build-plan.json \
  --output /private/external/qjs-classic-build/build-seal.json
python3 bench/milestones/qjs-classic-control.py plan-prepare \
  --build /private/external/qjs-classic-build/build-seal.json \
  --source /exact/original/input.js \
  --artifact /private/external/qjs-classic-artifacts/input.qjsc \
  --output /private/external/qjs-classic-artifacts/input.prepare.json \
  -- optional-program-arguments
```

`plan-prepare` emits a preparation command and separate source/bytecode command
arrays; it does not execute them. The source filename token and working
directory are preserved exactly. Execute its preparation command through the
campaign's common resource/perf chain, saving exit status, stdout and stderr.
All compile, serialization, wrapper write, fsync and helper setup/cleanup costs
belong to preparation. Record controller planning/hash/sealing overhead
separately if reporting end-to-end artifact-distribution preparation; do not
silently label only compilation as the whole distribution workflow.

```sh
python3 bench/milestones/qjs-classic-control.py seal-artifact \
  --plan /private/external/qjs-classic-artifacts/input.prepare.json \
  --stdout /saved/preparation.stdout --stderr /saved/preparation.stderr \
  --exit-code 0 --output /private/external/qjs-classic-artifacts/input.manifest.json
python3 bench/milestones/qjs-classic-control.py verify-known \
  --manifest /private/external/qjs-classic-artifacts/input.manifest.json \
  --source-sha256 EXPECTED_SHA256_FROM_FROZEN_INPUT_MANIFEST \
  --filename /exact/original/input.js
```

Reject nonzero preparation exits before invoking `seal-artifact`; the shown
zero is the recorded exit status, not an override for failure. `verify-known`
returns the exact command for the existing exec-stamp/rsswrap/perf chain. Run
this preflight before measurement; do not wrap the timed engine invocation in
the Python controller. Recheck identities after the campaign as with the other
frozen fixtures. Build/prepare manifests are private, trusted campaign inputs,
not authorizations to deserialize files supplied by arbitrary users.

All three helper invocations construct `execArgv` as
`[helper-executable, "--script", original-filename, ...program-args]` and
`scriptArgs` as `[original-filename, ...program-args]`. The required stock
comparison is **`qjs --script FILE args`**, matching the primary milestone
runner. `argv0` is each executable's own token. Cache path, operation and hash
are absent from program data. Source mode rejects `.mjs` files and performs
exactly one direct global JS_Eval; GLOBAL syntax rejects static import/export. It does not use compilation
plus EvalFunction to make the source parity control artificially resemble the
cached path. Optional stock command-line features such as REPL, `--std`, module
execution and memory/stack overrides are outside this default classic control.
Dynamic imports and dynamic eval inside a classic program retain stock behavior.

## Required checks after the build

`bench/milestones/qjs-classic-parity.js` is prepared source, not a passing test
result. Compare its exact stdout across stock `qjs --script`, helper source, and a fresh
helper bytecode process with identical filename/arguments. It covers global
this/declarations/descriptors, name/length/toString, navigator descriptor and
userAgent, args, dynamic eval, original error-stack filename, Promise jobs and a
qjs:std dynamic import. Add uncaught synchronous and rejected-Promise cases and
compare nonzero exit/error behavior. Preparation must produce empty stdout and
one `QJS_CLASSIC` proof, never the fixture's outputs.

Also require v3 normalized capability graph/fingerprint, every milestone and
workload result/digest, and repeated fresh-process proof of zero top-level
source compiles on bytecode loads. Mutated payload/header/source identity,
wrong build/filename, truncation/trailing bytes and module records must reject
without source fallback. Test malformed bytecode only as specifically prepared,
trusted negative fixtures under resource limits; ordinary mutation tests should
stop at SHA preflight. Check no source access on the hit path, including with
the original input unavailable after preflight. Measure source-shell parity
before interpreting bytecode differences, and keep stock QJS primary in reports.

## Initial functional finding and correction

The first stock parity probe at helper checkpoint `5fa1b821` failed its first
statement: default `qjs FILE` ran module-valid classic text as a module, so
top-level `this` was undefined. Evidence is preserved at
`/data/ferro-agents/lazy-advantage-20261031/qjs-classic-validation/run-1`.
No helper workload or cached comparison ran in that failed attempt.

Pinned `JS_DetectModule` (`quickjs.c:64847`) allocates a separate runtime/context
and compile-tests the entire input as a module. It is not a cheap token
classifier. Calling it from an explicitly classic helper both rejects many
valid classic scripts and adds an unreported compilation. The corrected helper
never calls it: explicit GLOBAL evaluation/compile-only is the single source
compilation. The already-published primary milestone runner used `--script`
and is unaffected. The parity fixture and observable execArgv now include that
option consistently. Rebuild/seal into a new `qjs-classic-build-v2` directory;
do not overwrite the first executable, header, build plan or failed logs.
