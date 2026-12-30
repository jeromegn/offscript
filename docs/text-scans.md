# Scanning text sixteen bytes at a time

Escaping a page, serializing JSON and searching strings mostly look for the next
interesting byte in one-byte text. Wasm GC arrays have no vector instructions,
so these loops used to check one element per iteration.

Three runtime functions now stand for such loops. They have ordinary Wasm
bodies, which every compiler can run, and the Wasmtime fork replaces calls to
them, by name, with inline SSE code
(`crates/cranelift/src/func_environ/byte_scan.rs`):

| Function | Finds |
| --- | --- |
| `fs_bytes_index_of_pair` | One byte followed by another: `indexOf`, `includes`, `split`, `replace` with a needle of two or more units. |
| `fs_bytes_index_of_set` | A byte below 128 in a set: a regular-expression class such as `/[&<>"']/`. |
| `fs_bytes_copy_until_set` | Copies up to such a byte: `JSON.stringify` of a string, up to what it must escape. |

The replacement makes no calls and has no safepoints. It checks the range once,
as the Wasm body does, and never reads past the array.
`OFFSCRIPT_BYTE_SCANS=0` keeps the Wasm bodies, for measurement.

Related regular-expression changes:

- A class may contain U+2028 and U+2029, as themselves or as escapes
  (`/[<>\u2028\u2029]/g` makes JSON safe inside a script). In one-byte text they
  cannot occur, so the scan above serves the rest of the class.
- The memo of recent `test` and `exec` results only covers subjects up to 256
  units. Comparing a longer subject with the remembered one costs as much as
  scanning it.

Tests: `tests/js/wave11-text-scans.js`, and `tests/byte_scans.rs` in the Wasmtime
fork, which compares the vector code with the Wasm bodies, traps and ranges next
to an array's end included.
