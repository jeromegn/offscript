# Symbol flags

Promoted module functions use shorter reads and flag updates for properties
named by the module's own symbols. This is enabled by default. Set
`OFFSCRIPT_SYMBOL_FLAGS=0` to use the generic operations.

```js
const kState = Symbol('state');
const kReading = 1 << 11, kEnded = 1 << 9;

if ((state[kState] & (kReading | kEnded)) !== 0) return;
state[kState] |= kReading;
```

The generic computed read first tests for array indices. Each operator is a
second call that boxes its result, and an update looks the symbol up twice.

## What changes

The key must resolve to a top-level `const` initialized by `Symbol(...)` or
`Symbol.for(...)`.

| Source | Compiled as |
|---|---|
| `o[k]` | `fs_symbol_read` |
| `o[k] = value` | `fs_symbol_store` |
| `o[k] & mask` | the read, then `fs_symbol_test`, which returns an i32 |
| `(o[k] & mask) === constant`, and `==`, `!==`, `!=` | the same, then an integer comparison |
| `o[k] \|= mask`, and `&=`, `^=` | `fs_symbol_cell`, then one helper that computes and stores |

The compiler computes a mask or constant from number literals and the module's
own numeric `const`s, combined with `+ - & | ^ ~ << >> >>>`. Other masks keep
the generic operator. Numeric constants elsewhere are ordinary reads.

A promoted unit gets one copy of each helper it calls (`src/symbol_flags.rs`).
The runtime is unchanged.

## Why it is safe

Nothing is remembered between two accesses. Each looks the key up in the live
receiver, so deletion, redefinition, freezing, a replaced state object and
calls in between need no invalidation.

- The helpers handle an Object without an internal value that owns the symbol.
  A Proxy has an internal value. For a read the property must not be an
  accessor. For a store (`fs_symbol_store`) the property must be writable,
  unpinned (`(flags & 257) == 1`), and not an accessor. For a flag update it
  must also hold a Number.
- Anything else calls the generic read, operator and store, with the receiver
  and key already evaluated. Getters, setters, first-time insertions, pinned
  protector bumps, non-writable rejections, and Proxy traps run as before.
- The initializer only selects sites. If a program replaced `Symbol`, the key
  fails the type test. An update then converts it once, as before.
- A mask's constants are checked for initialization after the read and before
  the store. The check runs no JavaScript, so the property found by the read
  is still the one to store to.
- A mask's constants are read in source order, and the first uninitialized one
  throws. A module's declarations run in order, so a constant declared before
  one already read needs no read of its own.

## Limits

- Only promoted functions of tiered modules change. Scripts, CommonJS files and
  eager modules do not. A module without such a `const` gets one look at its
  top-level statements and nothing else.
- At most 2,048 symbol and 2,048 numeric references per module, 40 KiB in
  all. The rest are generic.
- Not in modules with a direct `eval`, and not for imported symbols or
  constants.
- Generators and async functions use only the shorter read and store.
- Only the listed operators and operand order. `mask & o[k]` gets the shorter
  read alone. Other compound assignments, such as `+=` and `??=`, use the
  shorter read and store around the generic operator.
- An absent or inherited property is looked up by the helper and then again by
  the generic read.
- The speculative inliner does not know the helpers, so it can decline a small
  function that uses them.

`OFFSCRIPT_TIER_STATS=1` prints an `offscript-symbol-flags` line for each
function that uses a helper, with the `SYMBOL_*` bits of
`crates/wasm-runtime/src/lib.rs`. The native unit cache keeps units compiled
with the switch off apart (`-nsf`).
