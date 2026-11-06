# Tier 0 first-use native exceptions

Duplicate sloppy parameters now use one Scope cell per unique binding. The
initialization table stores each binding's last parameter index in flag bits
9 and above; mapped arguments visit only those final positions. Missing final
arguments initialize to undefined and leave earlier duplicates unmapped.
Ordinary register-only functions keep their existing initialization path.
The tiered cache identity is bumped for the metadata change.

Validation: `tier_boundaries_execute_and_tier_up` passes. The filtered independent
corpus for `tier0-duplicate-parameters` at infinity passes in both optimization
modes with zero first-use compilations. The regression covers missing arguments,
argument mutation in both directions, captures, and repeated calls. No benchmark
or checkpoint gates were run; removing first-use compilation is the expected
latency/memory benefit. Metadata size is unchanged; a parameter-name set is
transient during emission and duplicate functions allocate a Scope.

Remaining: direct-eval preparation contexts, unsupported initializers, async
resource scopes/for-of heads, BigInt literals, and global zero-counter assertions.
