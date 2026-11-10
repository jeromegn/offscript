# Ceiling of shorter inline cache hits (2026-11-09, measured, not built)

Question: if a shape fixed its prototype and a site held its holder, a
cache hit would be short enough to inline at every site. How much is that
worth, before changing the object model?

Measurement-only switches on main 75e46de1 (not in the tree; release,
linked units, instructions per run minus an empty run):

- **Methods:** every `fs_read_method_at` site takes an inline hit (receiver
  is an Object, its shape is the cell's, depth 1, the prototype's shape is
  the cell's, load the value) and calls the runtime's entry otherwise. This
  is about 8 machine instructions longer than the redesigned hit would be,
  and it misses dictionary holders, which the redesign would hit.
- **Reads and stores:** the existing inline hits (`inline_split_at`,
  `inline_store_at`) at every site instead of only in loops.

A prototype method call in a micro-loop: 282 → 235 instructions (the lookup
about 70 → 25). A plain call is 94.

| Workload | Methods | Methods, reads and stores |
| --- | ---: | ---: |
| zoo-richards | −2.8% | −6.0% |
| zoo-deltablue | −4.8% | −4.4% |
| app-eventloop | −1.4% | −1.4% |
| app-vdom | +0.5% | +0.2% |
| app-objects | +0.3% | +0.5% |
| app-classes | +0.5% | +1.2% |
| tooling-babel-parser | +1.7% | +1.3% |
| tooling-acorn | +3.5% | +1.6% |
| zoo-raytrace | +0.6% | +2.4% |
| geometric mean | −0.2% | −0.5% |

The parsers lose because their large prototypes are dictionaries and many of
their sites see several shapes: a site that misses pays the inline test and
then the whole entry.

## Conclusion

Shorter, inline hits are worth at most about 6% where every site hits and
nothing elsewhere. Putting the prototype in the shape would fix the misses,
not raise that ceiling, so the object model change is not justified by
lookup cost. What remains per method call after an ideal lookup (about 200
instructions against a plain call's 94 and an inlined callee's 0) is the
call itself, the callee's own reads and the arithmetic on untyped results:
removing those needs code specialized on what ran (callee inlining, typed
values), not cheaper caches.
