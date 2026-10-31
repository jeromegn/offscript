# Supplementary QuickJS-ng classic bytecode control

This is a preparation plan, not a measured result or a replacement for the
stock source-per-process QJS rows. The primary v3 normalization and batch screen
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
classic. The proposed loader never silently falls back to source execution.

## Context parity

Copy only the small shell setup/entry code into a new C tool; leave quickjs.c,
quickjs.h, regexp, Unicode, dtoa and libc sources unpatched. Match qjs.c:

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

The same new helper should have a source-evaluation mode, preparation mode and
classic-bytecode loading mode. Its source mode provides a parity control against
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
invalidation equivalent to Ferro's source-based CLI. If a matched source-keyed
cache control is needed, add a separately labeled variant that includes source
read plus an efficient pinned SHA256 validation inside the measured chain.
Do not use a slow ad-hoc scalar hash or an extra Python process to bias QJS.
Do not hide the validation-policy distinction or subtract its time afterward.

The loader emits a proof line only after ReadObject succeeds, reporting classic
tag, payload bytes, original-source identity and zero top-level source parses.
The source mode reports one top-level source parse. These counters do not deny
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
variant as distinct rows alongside Ferro eager/quick/full. Cache preparation is
not charged again per hit but remains visible for amortization/first-use costs.
OS caches are not flushed. Keep peak RSS, temporary decode buffers, persistent
cache footprint and program-live data separate.

Expected implementation is one small C entry tool plus a preparation/provenance
wrapper; core build is one standard-source compilation outside a quiet window.
Preparation is frontend/serialization work, not native JIT compilation; its
actual time, memory and cache size are unknown until measured. Do not claim a
cached edge from the source QJS baseline alone. The control is feasible through
the public pinned API, but it has not yet been implemented or measured.
