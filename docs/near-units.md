# Units near the runtime

On Linux x86-64, tiered Node and Fetch HTTP servers reserve a 256 MiB
inaccessible (`PROT_NONE`) virtual address window beside the shared runtime
immediately after loading it so that `.tier` units mapped later land within the
2 GiB reach of an x86-64 `call rel32`.

This is **enabled by default** on Linux x86-64 (`OFFSCRIPT_NEAR_UNITS=1`). Set
`OFFSCRIPT_NEAR_UNITS=0` to disable it. Other targets ignore the setting.

## How it works

The address space beside the runtime otherwise fills with thread arenas and GC
heaps before units load. Reserving a 256 MiB `PROT_NONE` window consumes virtual
address space only (no resident pages or swap). When a `.tier` unit is mapped
from disk:

1. A page-aligned piece of the window is unmapped and passed to `mmap` as a
   hint (never `MAP_FIXED`). If another thread claims the space or the window is
   full, the kernel places the unit elsewhere as before; direct-call linking
   always checks the actual distance.
2. When a near-mapped `MmapVec` / `Module` is dropped (after `munmap`), its
   `NearLease` best-effort re-reserves the freed page range as `PROT_NONE`
   (again without `MAP_FIXED`) and returns it to a coalescing free list. Adjacent
   freed ranges merge back together so unit replacement, consolidation, and
   long-running server churn do not exhaust the 256 MiB window.
3. File contents, cache keys, and page protections do not change.
