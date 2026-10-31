# Dispersion of canonical name offsets

Lazy-owned runtime-name reservations made the old small-cache bucket formulas
cluster nearby names. In a frozen deterministic native-hit workload, the 64-byte
reservation release used 23–31% more whole-process instructions for 8–32 keys and
16.5% more for 128 keys than the earlier placement-only release. All samples had
one native batch hit and zero compiler attempts. Those results establish a
recurring lookup/materialization cost; they do not isolate each cache's share.

The two-way offset-to-String cache now selects a set from the high six bits of
`offset * 0xc2b2ae35`, with 32-bit wrapping multiplication. The property-key
filter uses the same six-bit result. Exact cache tags, both ways, promotion,
UTF-16 length limit, retention bounds and collision fallback are unchanged.
No extra arrays, strings or roots are retained. The reverse-lookup expression
uses one multiply and an unsigned shift instead of two shifts, xor and mask.

Every property-filter producer and consumer must agree: the runtime helper is
updated together with the manually inlined compact-store producer in
`src/lookups.rs`. Generic stores, JSON bulk construction, constructor field
installation and global lexical filters use the helper; clone paths copy the
existing filter. The signed runtime shift followed by `& 63` yields the same
high six bits as the inlined unsigned shift. The 512-slot property/variable
lookup caches, shape table, global-slot hash and JS Map/Set hashes are unchanged.

The multiplier was compared with the old formulas, golden-ratio multipliers,
other odd constants and a full integer finalizer over common strides 4, 8, 16,
20, 28, 32, 40, 64, 128, 512 and 1024 at multiple low/high address phases. The
selected multiply kept every modeled set at two entries or fewer for up to 32
names, and for 64 names at 64/128-byte strides. A golden-ratio candidate had
worse clustering at 16-byte strides. This arithmetic model does not promise
uniform improvement: some longer sequences, including 20-byte strides, can have
more collisions than before. Adversarial offsets can collide under any bounded
cache. Release workloads must establish the practical balance.

An emitted-Wasm regression creates actual short-name offsets at all eleven
strides, warms 32 names per group, collects the heap, and checks repeated lookups
reuse the same String objects without further GC allocation. Existing tests
cover colliding names, unknown offsets, UTF-16 content and retention bounds.
A semantic fixture checks warmed compact-store paths against computed reads,
`in`, deletion, prototype lookup, Object.assign, class field construction, JSON
construction and lexical lookup; it also runs through the eager/lazy unit
matrix in both compiler configurations.

The selected checks passed: 33 lazy/lookup library tests, 30 JavaScript variants
across both compiler configurations, and 140 optimized `Object.keys` /
`Map.prototype.get` Test262 variants. Unchanged targeted and representative
release measurements remain pending. The existing exact lazy-native guards and
runtime-name storage policy are unchanged by this checkpoint.
