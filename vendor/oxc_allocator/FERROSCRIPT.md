Oxc allocator 0.157.0, from the crates.io release, MIT (package metadata).

Ferroscript lends ordinary arena chunks of at least 128 KiB from its bounded
preparation buffer pool. Large chunks use byte backing allocations, aligned
inside the owned allocation. ChunkFooter already records a separate backing
pointer and Layout; destruction uses that actual layout. The logical growth
size excludes spare pooled capacity and alignment padding. Fixed-size arenas
and caller-supplied raw parts retain their original ownership contracts.

The pooling implementation is in crates/preparation-buffer. Its thread-local
weak handle is attached by src/preparation_memory.rs; the existing warm pool
owns its budget and idle lifetime. The library selects no global allocator.

Only registered cold compiler storage takes this path. Unregistered, warm,
fixed-size, and >16-byte-aligned allocations use the original native path.
After an oversized parse, the next parse disables the raw reserve until idle
expiry; typed compiler storage still reuses across scripts. Final packing
releases cached blocks that cannot supply its known payload size.
