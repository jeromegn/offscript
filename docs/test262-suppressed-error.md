# SuppressedError

The native `SuppressedError` constructor and prototype follow the existing
Error construction path. Calls and construction create Error-branded objects
with non-enumerable `error` and `suppressed` properties, and an optional
message. Construction uses the existing new-target prototype handling.

The focused Rust regression passed; a separate Proxy-dependent regression
remains ignored until Proxy interception is implemented. In a matched
Test262 selection of all 22 `built-ins/SuppressedError` files (44 variants),
the baseline had 42 runtime failures and two cross-realm harness blocks. The
candidate passed 38 variants, failed four cases using Proxy-based new targets,
and retained the same two `$262.createRealm` harness blocks. Individual
retries reproduced the four failures, although the structured diagnostics did
not identify their precise throw sites. The matched candidate predates the
independent generator block-scope fix.

The combined implementation's fixed 559-variant sample had 443 passes. All
individual statuses matched the preceding generator-scope sample; the
SuppressedError sample case still exercises a Proxy-based new target.
The combined build also passed the four generator-scope regressions and the
focused SuppressedError test, with the Proxy regression ignored as above.

Runtime initialization retains one constructor, one prototype and the global
binding. Each instance stores two ordinary property-map entries and an
optional message; there is no new side table or cache. Runtime memory and
generated Wasm size were not measured.
