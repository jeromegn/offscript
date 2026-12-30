# Weak tables that die young

React and Next.js create weak maps and sets in every request, and nearly all of
them are garbage a moment later. Three changes keep that from costing a host
call and a growing registry.

- **Staging.** A realm's first weak table is announced to the host with a call,
  as before. If the runtime module exports `global/fs_weak_pending` and
  `global/fs_weak_pending_count` with the expected types, the host then lets it
  stage the next ones: the guest appends `(table, backing)` to an ordinary array,
  and every collection registers what is there before it traces anything. Until
  then a staged table is a strong reference, so nothing is lost. When the array
  is full the guest announces the next table, which empties it. A sandboxed
  guest whose weak tables are charged one by one does not stage
  (`stage: false` in `link_weak_table_publisher`).
- **Settled entries.** A minor collection skips a registered table if the table,
  its backing and all its pairs were old at the last collection and no card of
  theirs has been written since.
- **Roots.** A collection visits only the globals that can hold a reference to the
  heap, from a list made once per module, instead of all of the runtime's
  globals. A minor collection leaves out references to old objects.

The host-side code is in the Wasmtime fork
(`crates/wasmtime/src/runtime/vm/gc/ephemerons.rs`, `runtime/store/gc.rs`).
Changing `link_weak_table_publisher` affects every embedder: `src/javascript.rs`,
`src/sandbox/restricted/host.rs` and `crates/unikernel-host`.

Tests: `tests/js/wave11-weak-tables.js` and
`dead_weak_maps_and_ephemeron_chains` in `src/realms.rs`.
