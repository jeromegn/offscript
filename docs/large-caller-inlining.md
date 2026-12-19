# Inlining in large JavaScript functions

A large generated function can exhaust the native compiler's inlining
budget. The remaining calls include very small operations such as a type
test, a depth check, or a saved property-slot lookup. One invocation of a
render loop may issue hundreds of calls to each of these helpers.

## Linked runtime helpers

For whole programs the compiler copies selected linked runtime bodies into
large JavaScript functions. This uses the actual body from the selected
runtime. It runs after linking and before stack-trace call markers become
byte offsets. Rewriting and stripping those markers share a single code
section emission. Function indices, original direct call targets, tables
and `ref.func` references remain in place. This step skips images with
full local names or branch hints and whole programs with live tiering.

Large, eagerly compiled ES modules also inline private helpers from the
same unit. Imported runtime functions have no local body to copy. Tier 2
records split-unit templates before this pass and uses function indices
and data addresses that the pass preserves. The [dynamic rendering
measurements](dynamic-rendering.md) cover both linking modes.

Arguments are consumed once in reverse stack order. Each caller reuses
private scratch slots by helper and restores defaultable local values on
every invocation. Wasm's definite assignment rule applies to non-nullable
locals. A result block replaces the implicit function label. Branch depths
remain unchanged, explicit returns branch to that label, and a direct
tail call becomes a call followed by a branch. Helpers with exception
handlers, indirect tail calls or multiple results stay out of line. Calls still
trap or throw in the caller's original control context.

The pass considers bodies of at least 4 KiB including call-site markers,
largest first. Its scan is capped at 512 KiB of caller code per module.
Allow at most 256 extra locals per caller, and at most 24 KiB or 0.625%
of a whole-program input in additional code, whichever is smaller.
Separate ES modules of at least 64 KiB have the same absolute limit
and a relative limit of 1/67 of the module size.
Individual helper bodies are limited to 192 bytes, or 512 bytes for
indexed reads and string operations. Unselected sites retain the
existing calls. Source maps can add a little more space after this pass.

## Guarded Boolean exits

When the direct-call inliner cannot fit an entire leaf, it can still
prove the result for a class of arguments. For example, a predicate
`x !== null && typeof x === "object" && typeof x.run === "function"`
returns false for primitive strings and numbers without reading `run`.
A bounded interpreter walks only the selected path of the lowered body.
It accepts pure tests, known Boolean values and local scratch operations.
A possible trap, getter, mutation, dynamic result or unknown operation on
that path declines the transformation.

The existing target, realm, receiver, strictness and depth guards stay in
place. An exact primitive type check enables a constant result. A boxed
JavaScript object, proxy or any other value still executes the original
scalar function. The general call handles a changed target as before.
The compiler counts these partial exits against a 128-instruction
extension to the large-caller budget. Full inlining keeps its original
budget.

## Measurements

These are paired development runs of both changes on the integration
branch. Each pair used the same compiler binary and whole linking, with
the passes switched off or on at compile time. The warmed runs used CPU 5
and rendered after module initialization. Other development work was
running on the host. Each row is a median of the 4,000 minus 1,000
render delta, or 500 minus 125 for 96 products, divided by the extra
render count. These measurements cover rendering alone.

| Products | Pairs | User instructions per render | User cycles per render | GC bytes in both |
| ---: | ---: | ---: | ---: | ---: |
| 4 | 5 | 289,045 → 270,922 | 73,584 → 68,825 | 26,856 |
| 12 | 9 | 764,294 → 714,136 | 193,556 → 182,312 | 71,984 |
| 96 | 5 | 5,872,677 → 5,485,975 | 1,444,671 → 1,388,481 | 545,680 |

At 12 products the linked helper expansions alone used 728,829
instructions per render. The guarded exits saved a further 14,693.
Expanding larger RegExp and concatenation helpers gave back part of the
work reduction, so those calls stay in place. Five generated JS bodies
grew by 24,087 bytes in total in the 1,000-render build. Two checked
string operands in the main loop now use the linked helper bodies.

For 4,000 renders at 12 products, Wasm grew from 3,863,153 to 3,888,650
bytes (+0.66%). The native cache entry grew from 18,114,400 to 18,185,440
bytes (+0.39%). Median peak process RSS over five warm runs changed
45 → 46 MiB, 41 → 41 MiB and 50 → 53 MiB at 4, 12 and 96 products.
Resident GC heap stayed at 4.59, 5.35 and 10.49 MiB respectively.

The table below gives compiler medians for the six renderer modules and
three compiles each of a small Hono route and a Zod form. Total compiler
CPU and peak compiler RSS varied between runs. Both applications returned
the same output.

| Program | Linked inliner CPU | Total compiler CPU | Peak compiler RSS | Wasm growth | Native growth |
| --- | ---: | ---: | ---: | ---: | ---: |
| Renderer | 1.6 ms | 1,176 → 1,160 ms | 175.5 → 178 MiB | 0.66% | 0.39% |
| Hono | 0.9 ms | 877 → 844 ms | 155 → 152 MiB | 0.67% | 0.82% |
| Zod | 1.1 ms | 709 → 718 ms | 130 → 131 MiB | 0.34% | 0.19% |

The large-helper-branches regression exercises fixed and dynamic columns
in a loop, primitive values, a number wrapper with an observable getter,
a throwing getter, and a callback that mutates a later field. A separate
whole-module check compared 12,177 bytes of HTML containing escaped
punctuation and non-ASCII text, with identical results.
