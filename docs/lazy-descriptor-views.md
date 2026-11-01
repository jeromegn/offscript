# Large cached lazy descriptor views

Cached legacy FSLAZY01 programs can keep the descriptor bytes instead of
expanding every function, free binding and batch ID into separate vectors.
The specialization requires more than 512 functions and more than the shared
coalescing cap. Cold producers, small legacy descriptors and flagged FSLAZY02
records retain their existing Owned representation. Public APIs, wire bytes,
version, source identity, native keys and tier selection are unchanged. There
is no new CLI flag, sidecar, preparation step or global cache.

The existing FileStore `Vec<u8>` moves into the `Arc<Program>` owner directly;
converting it to `Arc<[u8]>` would copy the buffer. A u32 header-offset vector
provides constant-time batch lookup. Safe little-endian readers expose counts,
batches and function spans without constructing functions on native hits.
Actual compiler misses may construct requested function metadata on the stack
and iterate free records by value; no decoded mirror is retained.

## Eligibility and retained cost

Both absolute and proportional bounds apply. Backing capacity must fit the
existing 64 MiB descriptor limit. Checked arithmetic compares:

- actual backing capacity plus actual batch-index capacity in bytes;
- the original table lower bound: function count times `size_of::<Function>()`,
  free count times the free-entry size, batch count times `size_of::<Vec<u32>>()`,
  and the actual serialized ID count times `size_of::<u32>()`.

The index includes legacy duplicate/omitted IDs correctly; it does not assume
that ID count equals function count. Common Program, script-vector and shared
source costs cancel in this comparison, while the wire's script/header bytes
remain charged. Equal budget is allowed, so memory savings are not guaranteed.
An oversized capacity or script-heavy wire uses the original Owned decoder
without shrinking/copying the buffer. Temporary index bookkeeping is dropped
before that decoder allocates its tables. Identified fallback still hashes the
actual input bytes before the read buffer is released.

The recent-program cache remains bounded by 256 entries and 64 MiB of weighted
capacity; both byte and index capacities are included. Artifact, runtime
externref, State and compiler-request Arc ownership remain unchanged. Views
borrow only from their immutable Program, not from a temporary read or mapped
larger artifact. Registered source text was already Arc-shared and is unchanged.

On this 64-bit test build, Program remains 176 bytes and Tables occupies 72;
Function is 40 bytes and a free entry is 12. The synthetic real-size Base-shape
fixture has 11,468 functions, 19,943 free entries and 29 groups: 663,806 wire
bytes, exact backing capacity 663,806 and index capacity 29. Old/New registry
accounting weights are 790,868/710,114 bytes, including equal shared-source
weights; the difference is 80,754 bytes. This includes vector capacities, not
allocator rounding or observed RSS. It does not establish a resident-memory
improvement. A spare-capacity test verifies that the accounting increases by
actual retained capacity, while a valid 63 MiB buffer and a 600-script wire
verify Owned fallback.

## Validation and compatibility

Every function's script/batch/free bounds and UTF-8 endpoints, every serialized
batch ID, all region lengths and the complete input extent are validated before
views are returned. Free records permit every bit pattern as before, so their
bounded region can be checked without expanding its scalar fields. There are no
unsafe layout casts or unaligned typed references.

Legacy ignored flags, empty spans, duplicate/omitted IDs and canonical encoding
are preserved. Encoding emits semantic canonical fields, not arbitrary raw
bytes. Mixed Owned/Encoded definitions compare semantic fields and exact source
proofs; raw-byte inequality alone cannot reject equivalent definitions. Verified
native identity still binds the actual wire, including ignored bits. The
canonical-reencoding/full-source fallback domain, live-owner reuse order and
initialized identity family are unchanged. The 64-bit registry key alone is
never the verified identity proof.

Encoded records are above the coalescing count limit, so existing small/flagged
coalescing, overlap fallback, complete FSLAZY02 validation and stored Full-tier
behavior remain on the original Owned path. Guest source metadata bounds and
reflection, strictness, arity, captures and free-binding placement are unchanged.

## Evidence and limits

Focused tests compare the original decoder with the new path at 512/513 and the
Base-sized shape, across every truncated compact-fixture prefix, bad counts and
bounds, legacy unusual values, canonical/actual-wire identity, mixed live-owner
orders and capacity boundaries. Fresh child processes cover both compiler
configurations: Owned population, actual Encoded native replay with zero compiler
attempts, and genuine Encoded compilation after removing only private batch
native files. The tests evict recent owners before the first call, verify Store
pinning and require backing release after Store drop. Existing small/FSLAZY02
and lazy semantics checks remain relevant.

The earlier sealed diagnostic measured about 4.067 million Base instructions in
top-descriptor validation, including registration, validation, digest and registry
work. Avoiding expansion cannot remove all of that work. A 1–2 million instruction
saving per cached Base visit is only a planning hypothesis. No release benchmark,
TOTAL improvement, default-policy promotion or warm-parity claim is made here.
Detailed source, command and correctness evidence belongs in
`/data/ferro-agents/lazy-parity-20261101/descriptor-view-implementation-v1/`.
