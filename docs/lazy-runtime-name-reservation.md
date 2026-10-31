# Quantized runtime-name storage in lazy programs

A lazy batch may depend on canonical names created earlier by guest code.
Its own data/table bases can match a cached record while those names' offsets
vary. A recorded 256 KiB base-workload visit correctly rejected four native
batches after a shorter generated property key moved later canonical names by
four bytes. Aligning batch starts alone cannot absorb that dependency shift.

A split runtime with a pinned lazy Program now reserves each newly registered
name's text in 64-byte size quanta: names of 1–32 UTF-16 units reserve 64 bytes,
and names of 33–64 units reserve 128. Actual text length, copied bytes, canonical
table entries, hashes, name count and text-unit budget remain unchanged. Table
and index storage retains four-byte rounding. Ordinary stores keep the original
four-byte text allocation layout. All exact native-key and positive/negative
dependency checks remain in force.

The observed `closure_listenable_` prefix plus zero through six decimal digits
fits one quantum. With equal registration order/count and otherwise equal
allocations, its changing length therefore cannot move following names. This is
not a general cross-run address guarantee: crossing a quantum, adding/removing
names, or varying earlier allocations can still change offsets and safely miss.

The allocation helper checks the existing cursor/end by subtraction, rejects
rounding overflow, and checks fresh page growth against the representable
32-bit end before changing either global. Failed growth returns zero; registration
keeps its existing map-local fallback and disables further canonical additions.
Each failed helper allocation preserves its own cursor. Earlier successful
index/table allocations in the same registration may remain reserved if a later
allocation fails; registration has never been a transactional arena rollback.
The ordered table/index is published only after all allocations succeed.

Ownership comes from the existing nullable `fs_lazy_program` root, which is
pinned before user entry. `units::install` installs dynamic and lazy support
together for both optimized and unoptimized split runtimes. Eval and script
units use that shared runtime. Whole-module builds retain the original
return-zero runtime-name stub and do not reference the owner global. A zero
program hash is valid, so the nullable root is used instead of testing that hash.

The change adds no per-name host crossing, host allocation, retained map or new
root. It adds a small helper/ownership branch to new canonical registrations,
including ordinary stores, and extra reserved bytes only in lazy-owned stores.
It does not affect already registered names or calls to healed function bodies.

Offset-key hashing was audited because consecutive reservations share low bits.
Global slot tables use a full integer mix, Map/Set strings hash their text, and
the larger property/shape caches mix higher address bits. Two small auxiliary
structures have weaker dispersion: adjacent 64-byte names can share property
filter bits and collide in the two-way name-to-String cache. In a synthetic
aligned prefix, 16 such names occupy four String-cache sets with four names
each. This can increase filtering scans or enumeration work; no hash change or
claim of unchanged cache-hit rates accompanies this policy.

Additional payload reservation is 0–60 bytes per registered name: at most
983,040 bytes at the existing 16,384-name cap. The 262,144-unit budget still counts
actual UTF-16 text. A saved 64 KiB diagnostic has 1,414 names and 17,908 units;
without its length histogram those aggregates bound added payload reservation
to 51,852–84,840 bytes (50.64–82.85 KiB), rather than providing an exact cost.
The saved 16/256 KiB cases have 1,437/1,395 names; Acorn has 130 and network zero.

These payload bounds exclude page rounding and abandoned arena tails. Different
reservation sizes can also change when a later large unit needs a fresh region,
so total linear capacity is not bounded by the payload-padding sum. Each store
owns its pages and concurrent stores multiply them. Native/runtime code bytes,
reserved linear capacity, touched pages and resident memory require separate
release measurements; fewer allocations or more hits alone do not prove an RSS
improvement.

The integrated regression creates a varying guest property name and then a fixed
canonical name used by a deferred batch. It holds that batch's data/table bases
equal across stores: zero through six suffix digits reuse native code, while
crossing 32 to 33 UTF-16 units moves the dependency by 64 bytes and correctly
misses before learning the new state. Other focused checks cover eager and lazy
layouts, actual count/unit quotas, empty/long-name fallback, checked address
arithmetic, and failed growth without name-table publication. Optimized and
unoptimized split runtimes and dynamic script units are exercised. The selected
checks passed: 27 lazy library tests, four dynamic/runtime-name tests, 22
JavaScript variants across both compiler configurations, and 140 optimized
`Object.keys` / `Map.prototype.get` Test262 variants. Release cache-reuse,
performance and memory measurements remain pending.
