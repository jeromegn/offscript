# Block types in streamed encoding

## Symptom

TypeScript 5.9.3's `lib/typescript.js` (9.1 MB) did not compile as a
runtime-linked unit, which `ferroscript run FILE` uses by default:

    ferroscript compile typescript.js --link runtime -o out.wasm
    error: external multi-value block requires a preassigned type at byte offset 0

The same file compiled whole, but only because that failure was hidden:
with `FERROSCRIPT_ENCODE_DEBUG=1` the whole-module compile, and every build
of the shared runtime, printed
`encoding through text: external multi-value block requires a preassigned type`
and fell back to printing and parsing WAT.

## Cause

`encode::encode` streams large modules (`encode::streaming`): at least 4,096
functions when compilation is parallel, or 16,384. Streaming resolves a
*header* module once (declarations plus every function with an empty body),
freezes it, and then converts, resolves (`wast::Names::resolve_function`) and
encodes each function body independently in parallel.

A block type with parameters or several results, such as the property
lookup helpers' `(block $compact (param (ref $PropertyMap)) (result (ref
$PropertyShape)) ...)` in `src/lookups.rs`, needs a function type in the type
section. The text path gets it from `wast`'s type expansion, which appends
such types in the order the functions use them. Only raw instruction text
writes these block types (converted blocks carry no inline type), and the
header had no bodies, so the frozen interface never declared them and
`resolve_function` refused every one
(`vendor/wast/src/core/resolve/mod.rs`).

When the module is small enough not to free its compiler trees while
encoding, the caller fell back to the text path silently. A program unit of
at least `RELEASE_INSTRUCTIONS` (1,000,000) instructions frees bodies as it
encodes, so `units::emit_unit` cannot print it and returns the error. Both
conditions together (≥ 4,096 functions *and* ≥ 1,000,000 instructions, plus
any property read) are why the failure needed "more than about 1,350
functions" of TypeScript and neither half of a failing set failed alone.

## Fix

- `encode::streaming` walks each function's raw text in the order the
  conversion consumes it. Text that may hold such a block type
  (`may_need_block_type`: any `(param`, a `(result` group with several types,
  or two adjacent `(result` groups) is parsed, and the header function gets a
  body of just those blocks. The header's type expansion therefore appends
  exactly the types, in exactly the order, the text path would; the template's
  code section is replaced as before, so the bodies are never encoded.
- `wast::resolve` now keeps the expander's map of function types by signature
  in `Names`, and `resolve_function` gives such a block the index of its
  signature's type instead of refusing it. A block whose type the header did
  not declare (a filter miss) still fails, and nothing is mis-encoded.

The filter only decides what to parse; a false positive costs one parse of
that raw text. The serial scan (timing `block types`) takes 45 ms of the
TypeScript unit's 1.37 s encode; candidate texts are copied once and live
until the encode finishes. Modules below the streaming threshold do not run
it.

## Results

Release build, this host.

| | before | after |
|---|---|---|
| `typescript.js --link runtime` | error after 6.3 s, 719 MiB | 6.1 s, 746 MiB peak, 17.3 MB unit |
| `typescript.js` whole module | 15.3 s, 1,675 MiB peak (text fallback) | 6.1 s, 1,107 MiB peak (streamed) |
| first `--link runtime` compile, empty cache (runtime build) | 0.88–0.97 s, 196–199 MiB | 0.68–0.73 s, 115–119 MiB |

The whole module's sections other than the name section are byte-identical
before and after (generated label names differ between the paths), and the
cached runtime and the units of `tooling-acorn` and `zoo-richards` are
byte-identical. The runtime build now streams instead of falling back to
text.

`tooling-typescript-transpile` now runs natively as a unit with node's
digest (`in=44619 out=39694 diagnostics=0 hash=f3d76992 ts=5.9.3`).
Instructions (`perf stat -e instructions:u`, CPU 14, 8 iterations minus 0):

| engine | N=8 | N=0 | N − 0 |
|---|---|---|---|
| ferroscript (unit) | 8.198e9 | 0.276e9 | 7.921e9 |
| node --jitless | 9.030e9 | 1.059–1.081e9 | 7.95–7.97e9 |
| QuickJS-ng | 21.991e9 | 6.326e9 | 15.664e9 |

## Regressions

- `encode::tests::streaming_functions_match_legacy_encoding_and_restore_input`:
  blocks with parameters, several results, a reused appended type, a declared
  type of the same signature and nested raw text stream to the text path's
  bytes with 1 and 4 threads.
- `encode::tests::block_type_filter_finds_every_multi_value_signature`.
- `units::tests::large_units_stream_multi_value_block_types`: 4,100 functions
  of 48 property reads each (the smallest generated reproduction found; 32
  reads stay under the release threshold and only fell back to text), compiled
  as a unit with four compiler threads and run.
