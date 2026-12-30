# Inherited and absent reads without a site cell

A property site remembers one receiver shape. Some reads never fit: methods of
Functions, Arrays, primitives and typed arrays, dictionaries, and names that a
null-prototype object lacks. They used to walk the prototype chain every time.

**Null prototypes.** An `Object.create(null)` receiver whose shape does not hold
the name answers `undefined` at once: `events.newListener` in every
`emitter.on()`, for one. `fs_read_compact_miss` in `src/lookups.rs` tests this
before anything else.

**Any other receiver.** `fs_read_past_own` in `crates/wasm-runtime/src/wasm.rs`
proves that the receiver itself lacks the name, then asks the chain cache for
the rest of the chain. Such a record starts at the receiver's *first prototype*
rather than the receiver, under `FS_CHAIN_PAST` in place of a shape word. It
says whether the name is absent, or how many levels up and at which slot it is.

- The watch epoch invalidates it: every level's map is watched, and changing a
  watched map or link starts a new epoch, as for the records that existed
  already. A Function can be such a level (class statics), so changing the
  prototype of a watched Function starts an epoch as well.
- The slot is only a hint. The holder is found again by walking the recorded
  number of levels, and its key is compared before its value is used.
- Proxies, realm-tagged Functions, index-like names, the lazy `name`, `length`
  and `prototype` of Functions, canonical numeric names on typed arrays and
  inherited accessors take the general path.

`length` of a typed array subclass does not need a record: up to three ordinary
prototypes without a `length` are checked by their key filters before
`%TypedArray%.prototype`. A Node `Buffer` has two.

There is no new storage; records share the chain cache's existing table.

Measured by building with and without `fs_read_past_own` (one worker, 16
connections, one 40-second window each):

| Route | Requests/s | Instructions |
| --- | --- | --- |
| Next HTML | +2.5% | -2.0% |
| Next JSON | +0.5% | 0.0% |
| Nuxt HTML | +1.6% | -1.3% |
| Nuxt JSON | -1.4% | -0.3% |

Windows of the same build differ by up to 2%, so only the instruction counts of
the HTML routes are certain. Test: `tests/js/wave11-inherited-reads.js`.
