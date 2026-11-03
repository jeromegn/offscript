# Ferroscript changes to cranelift-frontend

Source: crates.io `cranelift-frontend` 0.137.0 (Cargo.lock checksum
`b929f09b82a270e2aae062945cf86cd9db39c59ad9bead6986ea6b09fcf8a969`),
selected through `[patch.crates-io]` in the root `Cargo.toml`.

Compile-time changes only; the generated CLIF is unchanged (identical native
code for the YouTube `base.js` unit, docs/compile-time.md):

- `src/lib.rs`: the crate's `HashMap`/`HashSet` hash with an FxHash-style
  hasher instead of std's SipHash. Every iteration over these maps either
  sorts first or does not reach the output (safepoint live sets are sorted
  before use; switch cases are sorted).
- `src/frontend/safepoints.rs`: the liveness analysis keeps its per-block
  live-in and live-out sets' allocations between functions (sets that grew
  beyond 64 entries are released).
