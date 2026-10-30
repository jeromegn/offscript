# Reproductions of the correctness gaps the benchmark suite found

Each script exits normally and prints `ok` when the engine is right, and throws (or fails to
compile) when it is wrong. Status columns are for the baseline commit `3662c9d` and trunk
`4c95a3f8` (checked with a `test262`-profile build; the scripts run unchanged on QuickJS, which
prints `ok` for all of them).

| Script | Gap | `3662c9d` | trunk `4c95a3f8` |
| --- | --- | --- | --- |
| `regexp-match-destructuring.js` | Destructuring, spread, `for-of` and `Array.from` of a RegExp match or `exec` result give `undefined` elements (`m[1]`, `m.length` work). Broke `tooling-terser`, `tooling-prettier`, the TypeScript compiler | fails | passes (7996c3a6) |
| `proxy-trap-keys.js` | A `set` trap forwarding a computed key to `Reflect.set` with the proxy as receiver corrupts the key; `get` traps see `undefined` keys for `arr[-1]`. `app-proxy`'s digest differed | fails | passes (7996c3a6) |
| `legacy-octal-escapes.js` | A sloppy script with `"\034"` is rejected at compile time ("Octal escape sequences are not allowed"); Annex B.1.2 allows it. `octane-earley-boyer` has 80 | fails | **still fails** |
| `make-code-load-repro.py OUTDIR` | Writes `code-load-order-a.js`: `eval` the Closure Library's `base.js`, then jQuery 1.7.2 (what `octane-code-load` does). `dynamic compilation failed: name out of bounds` from `link_names` in `src/dynamic.rs` | fails | passes (relocatable units) |
| the same, `code-load-order-b.js` | The same two evals in the other order: `Dynamic compilation of this source is not supported`, the guard for names a map interned locally (`docs/runtime-split.md`, "Canonical names") | fails | **still fails** |

At trunk `4c95a3f8` `app-proxy`, `tooling-terser`, `tooling-prettier`, `octane-code-load` and
`tooling-typescript-transpile` (`ts.transpileModule`) now run with digests identical to
QuickJS's; only `octane-earley-boyer` (octal escapes) does not compile. The workloads'
`notes` in `bench/workloads/*/workload.json` describe the baseline commit.
