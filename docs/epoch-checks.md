# Epoch checks

Compiled code reads the engine's epoch counter and compares it with the store's
deadline, so that the host can interrupt a script that runs too long, or make
an async store yield. Three rules in the Wasmtime fork decide where:

| Place | Checks |
|---|---|
| Function entry | unless the function provably runs a bounded number of operators |
| Loop | each time it repeats, at the end of the body, not when it is entered |
| Bulk memory, table and array operations | those of at least 1,024 elements, after the operation |

A check loads the deadline from memory. It used to keep the deadline and the
counter's address in registers, which most functions then spilled.

## Entries without a check

`wasmtime_environ::bounded_entry_functions` bounds the work of a call by the
longest path through a function's structured control flow, with its calls. Loops
do not count, because they check when they repeat. How much a function may do,
and what it may call, depends on who can enter it (`EntryRole`):

| Role | Entered by | May call without having checked |
|---|---|---|
| `Internal` | direct calls of its module | anything |
| `Exported` | direct calls of any module, the host | an unknown function, by an indirect call |
| `Escaping` | indirect calls as well | known functions only |

Every cycle of calls has to contain a check. An indirect call can only enter an
`Escaping` function, and one that makes unknown calls checks. Hence an
`Exported` function does not have to: a cycle through its indirect call goes
through a check on the other side. It does have to if it calls an import, since
a host function can enter an export.

## Direct exports

By itself a module cannot tell whether others only call what it exports. The
shared runtime promises it with the empty custom section
`offscript.direct-exports.v1`. Wasmtime then treats an export as `Exported`
unless the runtime itself references it (`ref.func`, an element segment, a
global or a table), and marks those that rely on the promise. Instantiating a
module that references a marked function fails, and so does making a reference
to one through the host's API.

Units keep the promise by construction. The runtime's manifest lists the exports
that it references itself. A unit that takes a reference of any other imports it
under another name and defines a function of the original name that calls it
(`reference_wrapper` in `src/units.rs`). References then lead to the unit's own
function, which follows the ordinary rules. User Wasm cannot have sections named
`offscript.*`.

## Effect

Instructions in user mode per request, one worker, against the same tree with
checks at every entry and loop header (two paired rounds each):

| | Next.js HTML | Next.js JSON | Nuxt HTML | Nuxt JSON |
|---|---|---|---|---|
| Checks at the end of loops, loops allowed in unchecked functions | -1.7% | -1.7% | -2.6% | -2.0% |
| Direct exports, longest path | -0.6% | -1.0% | -0.8% | -1.1% |

The first line gained 0.7% to 2.7% requests per second; the second was within
the noise.

Tests: `tests/epoch_bounds.rs` in the fork runs random programs of two modules
with host callbacks and checks that none runs longer than its bound without
being interrupted. `tests/epoch_inlining.rs` counts the checks in compiled code.
