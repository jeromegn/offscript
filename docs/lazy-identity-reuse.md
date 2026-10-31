# Reusing the lazy load identity

`lazy_identity` preserves the full SHA-256 digest already computed from the
ordered source sequence, compiler options, runtime variant and lazy selection.
Its first 64 bits remain the existing guest/descriptor-registry key. Native
batch identity now combines a versioned domain, all 256 input bits and the
SHA-256 digest of the actual descriptor bytes.

On a normal cached load, `decode_identified` verifies that the descriptor's
retained scripts equal the supplied scripts, in order. The owned CLI source
usually shares its pointer and length with the registry; separately allocated
input requires byte equality. Neither the program's short key nor the
reflection registry identity alone qualifies as this proof. The successfully
decoded bytes are hashed while the read buffer is already present. On a cold
compile, descriptor publication seeds the same digest from its existing
encoding. No encoded descriptor buffer is retained.

Descriptor-only recovery, including embedded-source recovery, retains a
separate full-source/descriptor hashing fallback. A Program's identity family
is fixed before registration. Reusing an existing live owner never changes
that family or overwrites its initialized digest. Verified registration also
checks any existing owner found through the short key: full input identities
when both are available, semantic descriptor fields and exact source bytes.
A mismatch leaves the old owner untouched and fails safely. Ordinary new
process loads have no old owner and need no extra descriptor comparison.
Both new domains naturally
invalidate previously stored native batches; descriptor and top-level native
cache formats are unchanged.

Expected recurring savings on normal used-batch visits are one complete
source SHA-256 pass and one descriptor allocation/re-encoding. The previous
base workload encoded 663,806 descriptor bytes on first native lookup. Only
the optional 32-byte input identity is newly retained per Program (including
its option discriminant/padding), accounted for by its existing bounded
registry weight. The descriptor hash moves to decoding/publication, so loads
that never invoke a deferred function now pay that hash; release comparisons
must include that case. Direct compile callers without descriptor publication
still encode once at first native lookup. No compiler, guest or batch module
allocation reduction is claimed by this change.

Focused library tests verify cold/cached identity agreement, pointer and byte
proofs, wrong script/order/count rejection, short-key registry mismatch,
actual descriptor-byte binding, runtime-variant separation, and live-owner
reuse in both fallback/verified orders. Runtime tests and immutable release
measurements are recorded separately under
`/data/ferro-agents/lazy-advantage-20261031/runtime/`.
