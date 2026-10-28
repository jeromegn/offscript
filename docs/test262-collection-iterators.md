# Map and Set iterator receiver checks

Map and Set iterator `next` methods now validate the receiver's iterator brand.
They accept another iterator of the same collection kind and reject forged or
cross-kind receivers. An exhausted iterator releases its collection reference
and continues to return a completed result on subsequent calls. The iterator
state is a separate record; the `next` functions are shared instead of creating
a closure for each iterator.

The focused Test262 selection changed from 0/4 to 4/4 passing variants. The
existing iterator objects still have own `next` and `Symbol.iterator`
properties; the intrinsic iterator prototype surface remains incomplete.

In an alternating local probe creating 3,000 Map and 3,000 Set iterators and
consuming 16 entries from each, seven process runs had median elapsed times of
2,548 ms before and 2,523 ms after. Three peak-RSS samples had medians of
736,648 KiB and 740,164 KiB respectively, with overlapping ranges. The probe
used separately precompiled Wasm files, so the measurements exclude JS-to-Wasm
compilation but include process startup, Wasmtime module compilation, and
execution. They do not establish an execution-only or runtime-memory change.
The generated Wasm grew from 1,055,157 to 1,058,807 bytes. The new record adds
an allocation per iterator while shared methods replace per-iterator closures;
the net allocation and live-memory effect has not been measured separately.
