# Guarded predicate regions in whole programs

The compiler can recognize a disjunction of at least three tests on a
local followed by a reused `typeof` result. An ordinary object or array
cannot equal a primitive. For strict identity comparisons against another
local or a whole-module constant, a different representation proves the
comparison false too. If these checks all succeed, set the short-circuit
temporaries to false and the type tag to `object` directly. Limit each
chain to nine tests and each function to four regions.

The fast path executes no JavaScript. The original code runs on a miss,
including when both operands could name the same object, the module cache
has not settled, or the runtime uses a custom type classifier. A getter or
other effectful test prevents the transformation. Linked units keep their
original code.

Within the existing large-caller guard budget, branches using a local
`Array.isArray` alias can consume its integer result directly. The guard
checks the builtin code index. A replacement, proxy, function wrapper or
`Array.prototype` uses the original call and result conversion. This shares
the same guard as the speculative inliner.

Whole-module scalar calls in large callers can also put the direct-target
check at the call site. This retains the code, realm, protocol and
strictness checks and the generic fallback. Limit the additional expansions
to the first 32 candidate sites per function and 96 across a module.
Feedback-driven dispatch keeps its existing policy.

## Isolated renderer measurements

These are paired development measurements of the three changes together,
with the same compiler binary and concurrent work elsewhere on the host.
Both versions used whole linking and rendered after module initialization.
The renderer warmed the native cache before timing on CPU 5 and checked
the UTF-16 output length. The table reports medians per render from the
4,000 minus 1,000 render delta, or 500 minus 125 for 96 products. Treat
cycle counts as indicative under this load.

| Products | Pairs | User instructions | User cycles | GC bytes in both |
| ---: | ---: | ---: | ---: | ---: |
| 4 | 5 | 340,304 → 325,538 | 84,334 → 82,587 | 27,096 |
| 12 | 9 | 907,106 → 866,808 | 223,739 → 218,104 | 72,368 |
| 96 | 5 | 6,955,222 → 6,646,838 | 1,719,568 → 1,652,749 | 548,864 |

The 12-product, 4,000-render Wasm grew from 3,854,839 to 3,858,087 bytes
(+0.084%). Median peak process RSS across five warm runs changed from
41 to 46 MiB for 4 products, 41 to 42 MiB for 12 and 51 to 48 MiB for 96.
Resident GC heap was unchanged at 4.60, 5.43 and 10.47 MiB respectively.
The isolated work reduction is about 4.4% across these payloads.
Cycle savings were smaller. They are not an estimate of HTTP throughput.

The focused regression covers object identity, getters, aliases, revoked
proxies and replacing a builtin with an arbitrary JavaScript function.
Additional whole-program checks enlarged the callers to exercise the
large-function budget. Three complete HTML outputs including non-ASCII
text and escaped punctuation matched byte for byte.
