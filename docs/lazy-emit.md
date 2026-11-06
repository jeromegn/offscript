# Lazy emission checkpoint fixes

Base: `69f47988`, branch `agent/lazy-emit`.

## Fixed failures

- The compact factory scanner treated a lexical declaration in a root `for`
  header as a function-body declaration because both have statement depth 1.
  Its creation plan omitted the loop environment. Binding analysis then told a
  promoted child to skip the environment holding `i`/`x`, causing the optimized
  lexical and iteration failures (and the swallowed async rejection).
  Eligibility now compares the declaration's source start with an actual root
  declaration statement. Loop factories retain full emission and exact owners;
  true root lexical factories remain lazy. This also covers for-in and for-of.
- `fs_dictionary_index` assumed the shared slot cache existed. Tier 0's per-site
  Function reader can call it with lookup optimization disabled, when the cache
  base is zero. `Promise.all` then wrote slot 7 at address 1782, overwriting four
  bytes of the runtime's `getOwnPropertyNames` name. Later first-call emission
  could not find the canonical name and produced a different property key.
  A temporary store watchpoint identified `fs_dictionary_index` through
  `fs_read_own_entry_at` / `fs_read_function_at`. Both shared-cache reads and
  writes now check the existing enable flag, retaining dictionary lookup.

Regressions: `tier0-deferred-loop-owners.js` exercises captured for/for-of/for-in
bindings across promotion; `tier0-deferred-name-integrity.js` checks static text
and subsequent first-call name lookup after Promise.all. Existing failures pass
without changing their tests. All diagnostic instrumentation was removed.

## Native work at infinity

The final encode-checked corpus with `FERROSCRIPT_LAZY_NATIVE_CACHE=0` reproduces
**131 native compilation attempts**, matching the checkpoint count. All 131
correspond to first-call emission failures; there are **zero name-collision
fallbacks**. These are not hotness promotions. Infinity disables the call-count
trigger, while an unsupported deferred body still compiles before executing it.

`c644e527` changed catalog selection from eager emission to guarded placeholders.
For admitted leaves, unsupported syntax/context is now discovered at first call
rather than preparation. The trace includes named expression self bindings and
immutable writes, private/super context, BigInt bodies, and other bytecode limits.
Examples: recursive `function f`, private `inc() { this.#v++; }`, and a generator
child containing `0n`. The native path preserves their original context and
semantics. Earlier zero runtime attempts did not count preparation's native
islands. Retaining this fallback avoids eagerly emitting every leaf again; full
support for those contexts is separate interpreter work.

All affected tests and attempted batches (optimized / unoptimized):

| tests/js case | Attempts |
| --- | ---: |
| `arithmetic-pair-locals` | 1 / 1 |
| `arrow-super-call` | 1 / 1 |
| `call-protocol-direct-calls` | 1 / 1 |
| `json-native` | 1 / 1 |
| `lazy-installed-closures` | 3 / 3 |
| `lexical-environments` | 4 / 4 |
| `named-function-expression-immutable` | 2 / 2 |
| `numeric-tail-calls` | 1 / 1 |
| `optional-chain-private-super` | 2 / 2 |
| `parallel-frontend-identities` | 1 / 1 |
| `private-logical-assignment` | 5 / 5 |
| `remainder-operator` | 1 / 1 |
| `runtime-logical-guards` | 12 / 12 |
| `scalar-self-tail-calls` | 2 / 2 |
| `simple-parameter-scope-rest` | 1 / 1 |
| `stack-overflow-accounting` | 3 / 3 |
| `stack-overflow-recursion` | 5 / 5 |
| `temporal-instant-duration` | 2 / 2 |
| `temporal-zoned` | 2 / 2 |
| `tier0-class-body-context` | 2 / 2 |
| `tier0-factories` | 1 / 1 |
| `tier0-factory-native-child` | 1 / 1 |
| `tier0-fallback` | 2 / 2 |
| `tier0-function-constructors` | 1 / 0 |
| `tier0-lazy-context` | 2 / 2 |
| `tier0-lazy-parse` | 1 / 1 |
| `tier0-shared-creators` | 2 / 2 |
| `typedarray_callback_methods` | 3 / 3 |
| `using-in-for-head` | 1 / 1 |

## Cost, ownership and compatibility

Shared runtime metadata, lazy root lexical/expression-arrow factories and leaf
base constructors remain enabled. The scanner adds one transient optional source
start and a constant-time comparison per declaration; it retains no extra AST or
per-function metadata. Only factories needing loop environments lose eligibility.
The dictionary helper allocates/copies nothing and adds no roots or cache storage;
with caching disabled it skips the invalid shared accesses. Its enable flag is
immutable, so folding in optimized runtimes is expected, not measured here.

There is no bytecode/descriptor/unit format change; cache identity stays v49.
No new YouTube, Zoo, RSS or code-size measurement was run. The integrator should
confirm the prior preparation gains with its checkpoint measurements. Remaining
costs include full emission for loop factories and first-call native fallbacks.

## Validation and handoff

- Reproduced every reported failure in the filtered corpus, including infinity
  for prelude_globals; disabled native caching also reproduced them.
- After fixes, focused encode-checked threshold-2 corpus: 16 cases, zero failures.
- Full encode-checked corpus, native cache disabled, both compiler variants:
  infinity **740 cases, 4,811,058 interpreter entries, 131 compilations, 0 failures**;
  threshold 2 **740 cases, 7,811 entries, 3,725 compilations, 0 failures**.
- Ordinary `js_regressions`, default and unoptimized: 8/8 deferred fixture cases.
  The strengthened static-name assertion subsequently passed both ordinary
  variants and filtered encode-checked infinity / 2 (2 cases each).
- Test262 threshold 2: **954/954 unoptimized and 954/954 optimized**.
  One initial all-passing run was invalidated by a concurrent CLI rebuild;
  the two recorded final runs used a stable CLI.
- Final `git diff --check` and `scripts/agents.py check --path .`: pass.

Lane-check directories: `language/statements/for`, `built-ins/Promise/all`.
`language/statements/for-in` and `language/statements/for-of` are useful additional
owner-layout coverage. Next: integrator checkpoint/performance comparisons;
then extend compact plans with explicit loop environments only if worthwhile.
