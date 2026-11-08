# hints-v2: making TypeScript hints pay off in `--mode js`

Lane goal: hinted generic code (Bowser running sourcemapped TypeScript with
`--mode js`) should be several times faster than untyped code, by selecting
representations behind guards with exact JS semantics. Background and the
existing facts: docs/typescript-hints.md.

## Benchmark

PLB nbody `6.ts` with `bodies[i]!` assertions (tsrs enables
`noUncheckedIndexedAccess`) and `n` substituted; 100k `advance` steps,
`ferroscript run --mode js`, cached unit, `perf stat -e instructions:u`.
The source is `agents/plb/target/plb/upstream/.../nbody/6.ts`; the copy and
sizes live in `target/hv2/` (not committed). Output checked against the
untyped run (`-0.169075164` / `-0.169079859`).

| Build | hinted | `--no-type-hints` |
| --- | ---: | ---: |
| main `3d99435a` (probe `ferroscript-main`) | 5.03 G | 4.79 G |
| + split property reads (commit 1) | 4.92 G | 4.60 G |
| + pair locals in guarded specializations (commit 2) | 4.30 G | 4.60 G |

On main, hints made nbody about 5% *slower* than no hints; now they make it
7% faster. Start-up plus compile of the cached run is about 0.12 G.

Other workloads, same method (main -> branch, hinted / `--no-type-hints`):
spectral-norm 7.ts at 1000: 58.27 G -> 58.27 G / 70.18 G -> 70.18 G (no
property arithmetic). binarytrees 1.ts at 15: 9.81 G -> 9.88 G / 10.41 G ->
10.48 G (+0.65%; start-up is equal, so it is in the run, about 5
instructions per node; cause not found yet, though no property read there
feeds an operator). Perf gate against main (CPU 15, 3 score repetitions):
Zoo instructions raytrace +0.4%, richards +0.3%, navier-stokes 0.0%,
deltablue -0.1%, splay +0.4%, crypto 0.0%; output +0.1-0.2%; no failures.
The stock Zoo files are time-based: their raw `run` instruction counts are
not comparable.

## What changed

1. **Split property reads** (`src/element_reads.rs`, `src/lookups.rs`,
   `src/numeric_locals.rs`). `o.name` feeding an operator becomes
   `$fs_property_split` (like an element read, `Repr::Element`): `(number,
   null)` for a Number. The site pass gives it a cell
   (`$fs_property_split_at`): the cached own compact data slot is read inline
   and a Number unboxed; anything else runs `fs_read_named_property_at` with
   the same cell. Cells key on shape id only, never on the name, so a cell
   must never be shared across keys: tier 0's creator sharing
   (`src/tier0/creators.rs`, `class_recipes.rs`) lists the new calls as site
   calls, and the 2-parameter fallback helper (used only without read sites)
   reads uncached. An equality test against a value not proven a Number
   (`queue.link == null`) keeps the boxed read: splitting it made richards
   and deltablue 1.6–1.8% more instructions, since the pair helper only
   materializes it again. `fs_element_other` is inline in the helper (a
   `select`; no `;;` comments in `flat_body` text, which joins lines).
2. **Pair locals in guarded inline specializations** (`numeric_locals.rs`,
   `analyze`). Arithmetic/lazy pair locals were limited to plain bodies;
   the hinted inline specialization (`boxed` parameters, typed-array
   `views`) got none, so `dx`, `vxi` and friends boxed on every write. Boxed
   hinted parameters are proven Numbers and never pair candidates; locals
   holding `undefined`-as-NaN already disqualify themselves. Separate typed
   functions (`tagged_return`) still get none.

Tests: `tests/js/property-split-reads.js` (accessors own and inherited,
valueOf, evaluation order, Proxy, primitives, functions, arrays, BigInt,
strings, undefined, added/deleted/redefined/frozen/dictionary shapes);
`tests/modules.rs` `hinted_field_arithmetic_keeps_untyped_behavior` (string,
getter, deleted field, string `dt`, BigInt bodies against `number` fields).
`units::tests::lazy_scalar_bodies_keep_property_sites` now expects the split
cached read.

## Where nbody's time goes now (hinted, perf with `FERROSCRIPT_PERF_MAP=1`)

Before commit 2: `set_property_value_at` 13%, `fs_pair_mul_sn_value` 12%,
`fs_property_split_at` 11%, `fs_pair_mul_rr_split` 11%, the body 10%,
`fs_box_number` 7.5%. Remaining per-step costs, in order:

- **Field writes box** (`bodyj.vx += ...`: 60 boxes per step) and go through
  `set_property_value_at` (~100 instructions). Lever 1 proper: f64 field
  storage. Every reader of `$PropertyMap $values` (about 140 sites in
  `vendor/jawsm/src/wasm.rs` and `src/`) would have to know a new slot kind,
  so the practical route is a V8-style *mutable box owned by the slot* that
  never escapes: generic reads copy it out (one allocation per generic read),
  typed reads and writes use the f64 in place. Wasm GC field mutability is
  invariant, so it must be a separate struct type, not a `$Number` subtype.
- **Site calls are not inlined** into the unit: `fs_property_split_at` is
  imported from the runtime (the runtime build defines it, so units import
  it by name). A unit-local copy, or a shape guard hoisted to loop entry for
  receivers that are `const` in the loop, would make each read a few loads.
- **`fs_pair_mul_sn_value`/`rr_split`**: products of pair locals still call
  helpers; with both operands Numbers the helper is a check and an `f64.mul`.
  Inline the null-companion test at the use.

## Next steps

1. Inline the split read's hit path into the unit (or a unit-local helper);
   then the same for `set_property_value_at` with an f64 value.
2. Owned mutable field boxes for objects whose declared fields are numbers
   (lever 1 proper), behind the shape guard.
3. Find binarytrees' +0.65% (perf diff of `checksum`/`createTree`).
4. Full plb-compare tables (QuickJS-NG, V8 jitless, native) for nbody once
   field writes stop boxing; nbody needs the `bodies[i]!` edit above.

## Notes

- Build the release CLI with `scripts/cargo.sh build --release --locked
  --offline --bin ferroscript -j 8` (own `target/`); `agent-cargo.sh build
  --release` is rejected by the wrapper (fixed test262 profile).
- This worktree's `target/` started empty; the pinned Test262 suite was
  reflink-copied from `agents/full-check/target/tools/`.
