# The GC heap in the `gs` segment

On x86-64 Linux compiled code addresses GC objects as `gs:[reference + offset]`.
The `gs` segment base holds the address of the running store's GC heap. Code
then neither loads the heap's base from the store context nor keeps a register
for it, and a field access is one instruction.

`Config::offscript_gc_heap_segment` requests this. It has an effect if the
target is x86-64 Linux, the heap cannot move (a 4 GiB reservation with guard
pages, not the pooling allocator) and the kernel lets programs write the segment
base (`FSGSBASE`, Linux 5.9 or later). Otherwise code loads the base as before.
The outcome is part of the compatibility check of serialized modules.
`OFFSCRIPT_GC_SEGMENT=0` turns it off.

## Who sets the base

The kernel saves the base per thread, and neither glibc, musl nor Rust uses `gs`
here. It therefore survives host calls, traps and unwinding, and only changes
where a thread starts to run another store's code
(`crates/wasmtime/src/runtime/offscript/segment.rs`):

- a call from the host into Wasm, and resuming an async fiber, which may have
  run on another thread. The base is written only if it differs: reading it
  takes about 3 cycles, writing it 44 on Zen 4;
- the end of a nested call, which puts the outer store's base back;
- creating the GC heap of a store that is already running.

## The card table

The card table of the generational collector lies at a fixed distance below the
heap in the same mapping. The write barrier marks a card with one store,
`gs:[(reference >> shift) - distance]`.

## Shorter code for objects

A server's request runs most of its code only a few times, so much of its time
goes into fetching code from the L2 and L3 caches. These passes of the Wasmtime
fork make the code that handles objects smaller. The first two need the segment.

- **32-bit addresses.** References are 32-bit indices. An access that adds only
  zero-extended terms uses the `0x67` address prefix, one byte, instead of a
  `mov` that clears the upper half of a register. `OFFSCRIPT_ADDRESS32=0` turns
  it off.
- **Null fields.** A new scope or async frame starts with most fields null. A
  store of one was 9 to 12 bytes of code for 4 bytes of zeros; these stores were
  28% of the code bytes that a Next.js page touched in application units. Runs of
  at least four are now 16-byte vector stores (`cranelift/codegen/src/zero_stores.rs`).
  The pass runs after loads were forwarded from single fields.
  `OFFSCRIPT_ZERO_STORES=0` turns it off.
- **Addresses after an allocation.** The fast and the slow path of an allocation
  both passed on the object's native address. It is now computed from the
  reference where they join, so it folds into each access
  (`object_addresses.rs`, `OFFSCRIPT_OBJECT_ADDRESSES=0`).
- **Type tests.** Whether an object is a struct, an array or either is one bit of
  its header, tested in memory.

In addition, a tail call leaves stack arguments alone that are already in their
slot, and a branch on `a | b` or `a & b` tells later branches about both halves.

Next HTML, one worker, against the build before: 32-bit addresses, addresses
after an allocation and tail-call arguments -2.9% instructions and +2.5%
requests per second; type tests and branch facts -0.5% instructions; null fields
-1.7% cycles and +1.6% requests per second.

`tests/heap_programs.rs` in the fork compares random programs with an
interpreter, with and without the segment, optimization and inlining.
