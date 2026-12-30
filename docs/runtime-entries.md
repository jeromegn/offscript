# Short entries of runtime operations

Compiled units call many runtime operations out of line. One Next.js page makes
about 1,300 computed reads (`text[i]`, `cache[8265]`) and hundreds of
`instanceof` tests, symbol reads and bit operations. Most need only a few loads,
but the complete operation keeps many values live, so setting up its frame costs
more than the answer.

`src/runtime_entries.rs` puts a short entry in front of each of these
operations. The entry tests its operands and answers the common case. For
anything else it tail-calls the complete body with the same arguments, before
any side effect.

Only the separately compiled runtime has these entries. Programs compiled as a
whole inline the common cases into their callers, and a standalone `.wasm` file
does not grow.

| Operation | Answered by the entry | State it keeps |
| --- | --- | --- |
| `a[i]`, small integer `i` | A dense array element, a string's unit, a plain object's property | 64 key strings for integers above 255 |
| `a[symbol]` | Goes straight to the symbol read | |
| `x instanceof C` | A plain object whose direct prototype is `C.prototype` or `Object.prototype`, for a constructor with a remembered, permanent `prototype` | |
| Symbol reads and additions | A prototype chain of plain objects that lacks the symbol | 128 proofs and 64 slot hints, integers only |
| `view.byteLength` | A view of an ordinary buffer at a site that saw one before | |
| `a & b`, `a \| b` | Two small integers | |

## When a remembered answer stops being valid

- **Key strings** are immutable. A slot holds the last integer that used it.
- **Symbol proofs** hold for two counters. One advances when a watched prototype
  object changes, the other when a symbol is added to a watched map or
  `globalThis` gets another prototype. A proof names the symbol and the prototype
  by number, so it keeps neither alive.
- **Slot hints** say where a symbol was last found in a long list, such as that
  of `globalThis`. The key in the slot decides, so deleting one needs no update.

If a counter runs out, the entries stop using proofs and the complete bodies
decide.

## Functions with more than four arguments

A strict function that ends in a call of itself (`return parse(a, b, c, d, e)`)
kept its general calling convention, with an argument array per call, if it
passed more than four arguments. It now has a body with scalar parameters like
other functions (`src/call_arguments.rs`). Such a body can observe only how many
extra arguments there were, so the self call passes that number. Functions that
read `arguments` or forward it keep the array.

## Measured

Next HTML, one worker: the entries take 1.8% of the instructions and 0.5% of the
cycles. Bit operations, scalar self calls and the ephemeron index of the garbage
collector together take another 0.9% of the instructions.

Tests: `tests/js/wave12-runtime-entries.js`, `tests/js/wave12-bit-entries.js` and
`tests/js/wave12-strict-tail-arguments.js`. Their expected output is Node's.
