# Inline zeroing of small fresh arrays

`array.new` and `array.new_default` zero a fresh numeric array through the
fill libcall (`memory_fill`, then the host's `memset`). For a short string's
backing array the call's fixed cost is several times the work. The vendored
Wasmtime (`emit_raw_array_or_table_fill` in
`vendor/wasmtime-internal-cranelift/src/func_environ.rs`) now stores the
zeros inline, as 8-byte words, when the array is fresh, the fill value is a
constant zero and the fill is at most 128 bytes; longer fills keep the
libcall. A fresh object's size is rounded up to 8 bytes and its elements
start on a multiple of 8 (checked from the layout), so the last word stays
inside the object. `FERROSCRIPT_INLINE_ZERO_FILL=0` turns it off.

## Measured (release, linked units, main d3702b1a, same binary off and on)

Instructions per operation in micro-loops, minus the loop itself:

| Operation | Off | On |
| --- | ---: | ---: |
| `a + b`, two 5-character strings | 888 | 862 |
| `a + "-" + b` | 1,640 | 1,586 |
| `"k" + i` | 580 | 552 |
| template literal with two parts | 1,643 | 1,587 |
| `s.slice(2, 9)` | 589 | 557 |
| `s.toUpperCase()` | 1,036 | 983 |

Workloads: app-objects −0.5%, app-json −0.5%, app-text −0.4%,
app-templating, app-functional and app-classes −0.3%, app-vdom −0.2%,
app-mapset and acorn −0.1%, richards, deltablue, raytrace, earley-boyer,
crypto and babel-parser 0.0%. The runtime's native code is 8 KB smaller.

## What this says about string cost

The libcall was about 3–5% of a short string operation, not the bulk of
it. For `a + b` on two 5-character literals, sampled by function:
`fs_string_concat` about 325 instructions, `fs_string_write` about 255 (a
literal lives in linear memory as UTF-16 and is narrowed into the byte array
one unit at a time), the two element reads about 80, and dispatch of the
`+` about 80. `s.slice()` on a literal spends about 195 in
`fs_memory_utf16_string`. V8's interpreter runs the whole `a + b` iteration
in 334 and QuickJS in 747 (ours: 862). The remaining gap is in the runtime's
string code (literals copied from linear memory unit by unit, and the fixed
work in concatenation), not in how Wasmtime fills or copies arrays.
