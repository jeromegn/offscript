# Standard API fixtures

`http-url-wpt.json`, `http-url-setters-wpt.json` and
`http-url-invalid-wpt.json` are subsets of the Web Platform Tests URL fixtures.
Their pinned upstream commit, source paths, counts and SHA-256 hashes are recorded
in `url-provenance.json`. The upstream BSD license is in `WPT-LICENSE.md`.

Selection:

- Constructor successes whose protocol is HTTP(S), whose base is absent or
  HTTP(S), and whose expected hostname contains no `xn--` label: 236 cases.
  Five require IDNA processing even though the resulting host is ASCII; these
  carry `ferroscriptUnsupported: "IDNA"` and must be rejected explicitly.
- Setters with an HTTP(S) starting URL and resulting URL, excluding expected
  punycode hosts: 145 cases. Two IDNA cases are explicitly unsupported and must
  leave the URL unchanged. The outer upstream object key becomes `attribute`.
- Constructor failures with an HTTP(S) input or HTTP(S) base: 201 cases.

Thus these fixtures test 374 supported successful constructions/mutations,
201 invalid inputs, and seven explicit capability rejections. They do not
represent the entire WPT suite or claim complete URL conformance.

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
`tests/http_url.rs` use the URL standard directly: [path encoding of `^`](https://url.spec.whatwg.org/#path-percent-encode-set)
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
to avoid depending on Ferroscript's existing large-number formatting bug.

`http-url-host.js` / `exerciseURLHost` adds 193 Deno 2.8.0 cases for IPv4
decimal/octal/hex forms, overflow, numeric/domain suffix classification,
percent decoding, ports, userinfo, authority terminators and setters. The
expected results are in `http-url-host.expected.json`; both the compiled Wasm
path and the QuickJS adapter's JS fallback execute against the same oracle.

`binding-extensions.js` runs with binding optimization enabled and disabled,
and was also checked with Deno 2.8.0. It covers observed/rebound `arguments`,
exception scopes, catch shadows, escaping closures, reentrant writes, hoisting,
dynamic globals and const errors. This extension preserves existing lexical
scope behavior; it does not fix JAWSM's known plain-block shadowing limitation.

`http-url-collections.js` / `exerciseURLCollections` adds 279 Deno 2.8.0
results covering path normalization, encoded dot segments, empty segments,
backslashes, Unicode, malformed query escapes, duplicate keys and live query
updates. `http-url-collections.expected.json` is the native oracle; compiled
Wasm and the QuickJS adapter fallback are both checked against it.
