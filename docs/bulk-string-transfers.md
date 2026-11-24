# Bulk string transfers across linear memory

String units cross between GC arrays and linear memory in four hot places:
the browser bridge (`br_encode`, `bp_tt_encode`, `br_decode`), string
literals (`fs_string_write_memory`, `fs_memory_utf16_string`), and RegExp
subject staging (`fs_regex_write_units`). Each used a scalar loop of one
`array.get`/`array.set` (bounds and heap-range checks on both sides) per unit;
the bridge encoder also made an out-of-line `fs_string_code` call and four
width tests per unit. They now use checked bulk primitives that the vendored
Cranelift lowers to one bounds check per side and a vector loop, with the
portable Wasm bodies as the definition (and as the code wherever lowering does
not apply: `FERROSCRIPT_CODEC_BULK=0`, 32-bit hosts, unexpected signatures).

## Browser bridge

`br_encode` and the trusted-types encoder `bp_tt_encode` are one generator,
`browser::encoder(module, name, limit)` (the trusted encoder used to be a
textual clone with its limit substituted). After `ToString` and one flatten:

- One-byte strings alternate ASCII runs and single Latin-1 units. A run is
  `fs_codec_ascii_gc` (16 bytes per vector step) and `fs_codec_copy_to_memory`
  (a `memcpy`); a Latin-1 unit is two stored bytes. A string whose first run
  covers it entirely gets `FS_STRING_ASCII`, so later crossings skip the scan.
- Two-byte strings alternate ASCII runs (`fs_codec_ascii_chars`,
  `fs_codec_narrow_memory`) and single scalar values, encoded as before:
  surrogate pairs combine, lone surrogates become U+FFFD.
- The limit semantics are unchanged: a result over `limit` bytes throws
  (`br_check(7)`), never splitting a scalar value.

`br_decode` scans its input with the SIMD `fs_codec_ascii_memory` and, for
ASCII, copies it once into a one-byte ASCII string (`fs_codec_copy_from_memory`).
Other input is copied the same way into the decoder's array and decoded by
`fs_http_utf8_decode` as before.

The kernels exist only with text codecs or WebCrypto, so
`text_codec::ensure_bridge_kernels` defines any missing one with its portable
body when the boundary is installed, and `text_codec::configure` keeps them
when it runs after the boundary.

## Literals and RegExp subjects

Four new primitive kinds (`FERROSCRIPT_TEXT_CODEC_NAMES` 13 to 16,
`vendor/wasmtime-internal-cranelift/src/func_environ/text_codec.rs`):

| Function | Transfer |
| --- | --- |
| `fs_string_narrow_from_memory(StringBytes, start, address, count)` | UTF-16 in memory 0 to the low bytes of a one-byte array |
| `fs_string_units_from_memory(StringChars, start, address, count)` | UTF-16 in memory 0 to a two-byte array |
| `fs_regex_widen_units(StringBytes, start, address, count)` | one-byte array to UTF-16 in the RegExp engine's memory |
| `fs_regex_copy_units(StringChars, start, address, count)` | two-byte array to UTF-16 in the RegExp engine's memory |

The engine's memory is the one the module exports as `fs-regex:memory` (or
`fs-engine:regex:memory` once loading is deferred). Each lowering checks the
array range, then the memory range of `2 * count` bytes (exact in 32 bits once
the array check has passed), then runs 16 (widen/narrow) or 8 (copy) units per
vector step and a scalar tail.

`fs_string_write_memory` is one call of the first two.
`fs_memory_utf16_string` classifies the literal with `fs_memory_kind` (which
stops at the first wide unit) and makes one bulk copy, instead of a
classify-while-copying scalar pass. `fs_regex_write_units` is one call of the
last two after flattening.

## RegExp class scan

`fs_regex_ascii_scan` (a whole positive ASCII class without folding, matched
without the engine) resolves the subject's backing and array once and folds
the four bitmap words into two 64-bit masks before the loop, instead of a null
test, a checked cast and a word index per unit. `test` now scans subjects of
any length (it stops at the first match); global functional replace takes
subjects up to 255 units, the most whose two 1-based offsets fit a byte each
(previously both stopped at 64). Ropes are flattened, as the engine path
would; two-byte subjects still go to the engine.

## charCodeAt

`intrinsics::localize_strings` now gives every unit that calls `charCodeAt`
its guarded unit-local copy, not only units calling it in a loop, so Cranelift
can inline it into straight-line tokenizer code. `charAt` and `codePointAt`
remain loop-only.

## Measurements

CLI kernels, user-space instructions, best of three runs, minus an empty
script (30.2 M); baseline is the CLI built before this change.

| Kernel | Before | After | Change |
| --- | ---: | ---: | ---: |
| `literals.js` (200k template-like concatenations) | 600.2 M | 532.2 M | -11.3% |
| `regex_exec.js` (`/-([a-z])/g` and `/^-ms-/` on 64 distinct 200-unit subjects) | 607.0 M | 518.5 M | -14.6% |
| `split_lines.js` (`split(/\r\n?|\n/)` of a 40-line document) | 252.7 M | 217.0 M | -14.1% |
| `regex_test.js` (Handlebars `escapeExpression`, 70-unit strings) | 1,298.2 M | 1,246.0 M | -4.0% |

Output size: -152 bytes for a minimal program and for programs using RegExp.
The kernels are in `/data/tmp/bowser-claude/snappy-f2/bench`.

Bridge, `realms::tests::bridge_utf8_transfer_cost` (16 KiB of list-item HTML,
library-test engine without module-wide inlining), instructions per byte:

| Call | After |
| --- | ---: |
| `br_encode`, ASCII (`bp_tt_encode` the same) | 0.30 |
| `br_encode`, one-byte with a Latin-1 unit every ~110 | 2.08 |
| `br_encode`, two-byte with an em dash every ~110 | 5.15 |
| `br_decode`, ASCII | 1.60 |

The old encoder was not measured in this harness; the runtime audit measured
about 188 instructions per byte for 16 KiB of ASCII `innerHTML` through
`bp_tt_encode` in Bowser (`host_innerhtml_16kb`), where `bp_tt_encode` and
`fs_string_code` were 12% of TodoMVC-jQuery's instructions.

`scripts/perf-gate.py` against the same baseline passes every check: Zoo
instructions within 0.0% except splay (-1.8%), compile instructions within
0.0%, output -152 bytes per workload.

## Tests

- `realms::tests::bridge_utf8_transfer_matches_text_encoder` compares both
  encoders with `TextEncoder` for 59 strings: every storage kind (one-byte,
  two-byte, ropes, slices of either), lone and paired surrogates, astral
  characters, run boundaries around the vector widths, and both sides of
  each limit; it decodes valid results back to the original string.
- `realms::tests::bridge_utf8_transfer_without_codecs` runs the bridge in a
  runtime without text codecs or WebCrypto.
- `tests/js/string-bulk-transfers.js` covers literals of each width, class
  scans and functional replace at the old and new bounds, and subject staging
  with global, sticky and unicode flags and `lastIndex`.
- `realms::tests::bridge_utf8_transfer_cost` (ignored) reports instructions
  per byte for 16 KiB of HTML through each bridge function.

Gates at this commit: the library tests of the touched modules (57, plus the
two bridge tests), `js_regressions` with `default,unoptimized` (1,932 passed),
and a Test262 selection (RegExp `test`, `exec`, `@@replace`, `@@split`; String
`replace`, `replaceAll`, `split`, `charCodeAt`; string and RegExp literals:
1,570 of 1,570 variants pass).
