# Warm lazy name linking

The measured large-fixture names ceiling is10.361M instructions across12
requests: canonical guard4.381M, registration5.004M, map-local filter0.976M.
There are11,496 positive dependencies and2,212 new-name checks. This lane keeps
positive text-to-exact-offset validation unchanged; membership by offset alone
has no accepted uniqueness proof.

The first change computes each new name's FNV from the validated record bytes
once and carries it through negative collision probing, the map-local filter and
index insertion. Every canonical match still compares full UTF-16 bytes and
checks the exact offset. Hashes are not serialized or accepted as proof.
Filtered views retain the offset/text/hash association and original order.
An empty map-local filter returns without per-name iteration; a nonempty filter
retains the existing two-bit guard, value-only exclusion and key-name rejection.

Scratch ownership is one optional boxed u32 array in the current link record:
four bytes per new name,8,848 bytes cumulatively across the measured12 requests,
with only the active record live. Worst-case scratch is at most32MiB under the64MiB
record cap (name ranges consume eight bytes each). It allocates no name strings and retains no
record beyond its existing link lifetime. The record remains bounded at64MiB;
its name count is independently bounded by the encoded8-byte ranges. Existing
compiler-view ownership and table/index growth are unchanged in this checkpoint.
The shared filter helper materializes only one view vector after an exclusion;
the usual path needs no filtered vector. The empty-filter check scans at most
8KiB per request and may lose for tiny nonempty records; measurement is pending.

Expected benefit is removal of up to two repeated new-name hashes and most
empty-filter per-name checks. The11,496 positive-dependency hashes remain, as
does first-append index rebuilding. This is a bounded partial reduction, not a
claim to remove the whole names ceiling or measured application penalty.
No production default, hash algorithm, index-slot dispersion or runtime-name
reservation quantum is changed.

Validation in progress. Focused native library selection8/8 passed, including
explicit deferred execution and zero-translation native replay in both compiler
configurations; the initial
unfiltered library invocation was stopped and is not counted as validation.
The selected JS fixture is running in both ordinary compiler configurations;
its initial assertion was corrected to expect32 then33 after mutation. Failed
fixture runs are retained and are not engine regressions or passing evidence.
Evidence is outside the repository at
`/data/ferro-agents/lazy-warm-fix-20261101/names/`.
