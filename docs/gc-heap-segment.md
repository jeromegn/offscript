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
