Vendored from https://github.com/drogus/tarnik at
`303de23d370a06f7a3656af714765df42d1b2893`, `ast/` subtree.
The upstream Apache 2.0 license is included as `LICENSE.md`.

Local changes:

- Make the manifest standalone, retaining the upstream dependency versions.
- Correct the cursor's stack effects for all six integer shift instructions:
  each consumes two operands and produces one result. The former unary effects
  split declaration initializers incorrectly during JAWSM's hoisting pass.
  JavaScript regression coverage lives in `tests/bitwise.rs`.
- Add fixed typed function tables, active element initialization, and
  `call_indirect`, including its argument/index stack effects. Ferroscript's
  function-table pass uses these after the original lowering passes.
- `WatModule::data_hints`, `raw_hints` and `add_raw_data_hinted`: place a
  string or raw data at the address an earlier version of a unit gave the
  same bytes (`data_hint_key`), each address at most once, for Ferroscript's
  layout records (docs/compile-reuse.md). Unset, nothing changes.
- `Name` shares immutable IR names with bounded thread-local interning and
  textual ordering/hashing across workers. Instructions, declarations and
  local analysis can clone names without copying bytes. Global declarations
  keep their String API for adapter compatibility; external text and layout
  serialization remain strings. See `docs/interned-names.md` in Ferroscript.
  The optional host-side `tokens` feature supports the procedural macro.
- Add `WatModule::reference_tables` for bounded collector-visible `anyref`
  scratch tables. They are printed in deterministic name order after the code
  tables; tier 0 keeps its recursive register windows here. Default is empty.
- Hash the per-unit frozen-function override map with foldhash, as the existing
  function-name index does. Keys are compiler-issued SlotMap identities; the
  overlay's copy-on-write behavior, key validation and lifetime are unchanged.
  See `docs/zoo-perf.md` for the fixed-work eval measurements.
- Represent multiple scalar results in an import declaration as a boxed slice, preserving the 24-byte WasmType layout.
  The Browser compiler uses this for direct host tuple returns. See
  [typed Browser bindings](../../docs/typed-bindings.md).
- Use the same global declaration order in both encoders. A linked Browser
  runtime groups its exported realm-bank cells in field order for bulk transfer.
