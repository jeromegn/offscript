# Map and Set iterator receiver checks

Map and Set iterator `next` methods now validate the receiver's iterator brand.
They accept another iterator of the same collection kind and reject forged or
cross-kind receivers. An exhausted iterator releases its collection reference
and continues to return a completed result on subsequent calls. The iterator
state is a separate record; the `next` functions are shared instead of creating
a closure for each iterator.

The initial focused Test262 selection changed from 0/4 to 4/4 passing
variants. A later prototype correction places `next` and `Symbol.toStringTag`
on separate shared Map and Set iterator prototypes, which inherit the shared
`%IteratorPrototype%[Symbol.iterator]`. Generator iterators also inherit that
identity function rather than shadowing it. Equality now compares Promise,
Generator and AsyncGenerator values by identity; the AsyncGenerator path is
not yet executable through supported JavaScript syntax. On matching Map/Set
iterator selections, 32/44 variants passed before and 44/44 after. A selected
generator prototype suite stayed at 6/6. One existing Rust generator tag test
was corrected to inspect `%GeneratorPrototype%`, two prototype hops from the
instance, matching the pinned Test262 test. Reports are
`/data/offscript-set-iterator-next-before.json`,
`/data/offscript-set-iterator-next-after.json`,
`/data/offscript-set-iterator-generator-before.json` and
`/data/offscript-set-iterator-generator-after.json`.
The integrated fixed sample improved from 431 to 433 passing variants out of
559; the two Set iterator `next/name.js` cases changed to pass and all other
statuses were unchanged. This stratified sample is not an overall conformance
rate; its report is `/data/offscript-iterator-integrated-sample-559`.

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

For the subsequent prototype correction, a guest-timed probe of 1,000,000
Set iterator `next` calls took medians of 5,045 ms before and 5,104 ms after
(three runs each). That small difference is not conclusive. Probe Wasm grew
from 1,064,772 to 1,065,429 bytes. Each iterator avoids storing two own method
properties; the runtime creates two shared collection iterator prototypes per
realm, and `next` is now inherited. Net runtime allocation and RSS effects have
not been measured.
