# Standard API fixtures

`http-url-wpt.json`, `http-url-setters-wpt.json` and
`http-url-invalid-wpt.json` are subsets of the Web Platform Tests URL fixtures.
Their pinned upstream commit, source paths, counts and SHA-256 hashes are recorded
in `url-provenance.json`. The upstream BSD license is in `WPT-LICENSE.md`.

The selection covers 381 successful constructions and mutations plus 201
invalid inputs. It includes seven IDNA cases whose expected host is ASCII.

- 236 constructor successes use HTTP(S) with an HTTP(S) or absent base
  and an expected hostname containing no `xn--` label.
- 145 setters have an HTTP(S) starting URL and resulting URL, excluding expected
  punycode hosts. The outer upstream object key becomes `attribute`.
- 201 constructor failures have an HTTP(S) input or HTTP(S) base.

`http-url-operations.js` and `collections.js` contain additional behavioral
exercises. The checked-in expected JSON was generated using Deno 2.8.0 native
implementations. To regenerate one after intentionally changing its cases:

```sh
deno eval --no-config 'const source=await Deno.readTextFile("tests/fixtures/collections.js"); await Deno.writeTextFile("tests/fixtures/collections.expected.json", JSON.stringify(new Function(source+";return exerciseCollections();")(),null,2)+"\n");'
```

Use `http-url-operations.js`, `http-url-operations.expected.json` and
`exerciseURL` for the URL exercise. Tests execute the actual compiled guest
implementation; the frozen oracle does not substitute for executing Wasm.

`http-url-allocation-paths.js` / `exerciseURLAllocationPaths` uses the same Deno
2.8.0 oracle procedure for ASCII, Unicode, malformed percent sequences, query
cache invalidation, live iterators and reentrant coercion. Two assertions in
`tests/http_suite/http_url.rs` check [path encoding of `^`](https://url.spec.whatwg.org/#path-percent-encode-set)
and [internal query serialization](https://url.spec.whatwg.org/#concept-urlsearchparams-update).
Deno 2.8.0 leaves `^` literal in paths and invokes a user-overridden
`URLSearchParams.toString` during updates; these are excluded from its oracle.

`http-string-search.js` / `exerciseStringSearch` uses the same Deno 2.8.0
procedure for `indexOf` and `split`: UTF-16 boundaries, empty/overlapping matches,
position/limit normalization, conversion order, exceptions, custom `Symbol.split`
and independence from overridden public array/string methods. Its expected JSON
is stored compactly (one exercise per line).

`bulk-builtins.js` supplies `exerciseExtrema` (76 cases) and `exerciseSlice`
(873 cases), frozen in `math-extrema.expected.json` and
`http-slice.expected.json` using Deno 2.8.0. These cover signed zero, NaN,
infinities, coercion order and errors, UTF-16 boundaries, and public-method
overrides. The extrema fixture classifies the exact value `1e300` as `large`
to avoid depending on Offscript's existing large-number formatting bug.

`http-url-host.js` / `exerciseURLHost` adds 193 Deno 2.8.0 cases for IPv4
decimal/octal/hex forms, overflow, numeric/domain suffix classification,
percent decoding, ports, userinfo, authority terminators and setters. The
compiled Wasm results are checked against `http-url-host.expected.json`.

`binding-extensions.js` runs with binding optimization enabled and disabled,
and was also checked with Deno 2.8.0. It covers observed/rebound `arguments`,
exception scopes, catch shadows, escaping closures, reentrant writes, hoisting,
dynamic globals and const errors. This extension preserves existing lexical
scope behavior; it does not fix JAWSM's known plain-block shadowing limitation.

`http-url-collections.js` / `exerciseURLCollections` adds 279 Deno 2.8.0
results covering path normalization, encoded dot segments, empty segments,
backslashes, Unicode, malformed query escapes, duplicate keys and live query
updates. The compiled Wasm results are checked against
`http-url-collections.expected.json`.
