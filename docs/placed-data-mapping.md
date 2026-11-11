# Mapping a cached script's placed data copy-on-write (2026-11-11)

A cached lazy script's link record (`fslazy2`, `src/dynamic/lazy_script.rs`)
keeps the unit's placed data at a page-aligned offset. On the warm page
(`shared-bench/page.js`) that data is 4,672,156 bytes. Today it is read into
a host buffer (about 1,150 faults) and then copied into the runtime's linear
memory (1,141 more). `src/placed_data.rs` puts it there straight from the
file instead:

- With the switch on, the whole pages are mapped `MAP_PRIVATE | MAP_FIXED`
  and the last partial page is read in.
- Otherwise the bytes are read (`pread`) straight into linear memory.

Either way there is no host buffer.

## The Wasmtime API (vendored, `ferroscript.patch`)

`wasmtime::Memory::ferroscript_map_file_private(store, offset, file,
file_offset, len)` (unsafe) maps a file range over an accessible range of a
linear memory. It returns `Ok(Ok(()))`, or `Ok(Err(reason))` when it does not
map. The reasons are: unsupported platform, no signal-based traps, shared
memory, pooled memory, unaligned, outside the memory, not a regular file,
beyond the file's end, too many mapped ranges, and mmap failed. On a decline
the caller writes the bytes itself.

What it establishes against Wasmtime's own bookkeeping:

- **Image slot and reset on reuse.** Ferroscript uses the on-demand
  allocator, and no pooling allocator anywhere in `src`.
  - An on-demand memory's `MemoryImageSlot` is never reused. Dropping the
    store drops the `MmapMemory`, which unmaps the whole reservation, file
    ranges included.
  - The registry entries are released first. `LocalMemory` declares its
    `ferroscript_file_ranges` field before `alloc`, so it drops first.
  - A pooled slot is reset with `madvise(DONTNEED)` or by remapping
    anonymous memory (`clear_and_remain_ready`). On a private file mapping,
    DONTNEED reads the file again instead of giving zeros. So
    `Memory::new_static` marks pooled memories and they decline ("pooled
    memory").
- **`memory.grow` after mapping.** The runtime's 32-bit memory has a 4 GiB
  reservation plus a guard, so growth within capacity only makes new pages
  accessible (`set_heap_limit` / `grow_to`). Growth never touches the mapped
  range, and Wasmtime asserts the base does not move. A memory that could
  move (`memory_may_move`, growth beyond capacity) copies its bytes into the
  new allocation, reading through the mapping. Its registry entries are then
  dropped.
- **Guard pages.** The range must lie within the accessible bytes
  (`offset + len <= byte_size`). Guard pages are never mapped.
- **Code that assumes anonymous zero-fill.** Each case is handled:
  - Wasmtime's `discard_unused_pages` (DONTNEED, used by the GC heaps'
    reclaim) refuses a memory that has file ranges.
  - Ferroscript's `discard_linear_run` (DONTNEED on a dead large
    `ArrayBuffer`'s run) checks `wasmtime::ferroscript_file_mapped` and
    keeps such a run.
  - The pooling decommit paths are excluded, as above.
  - No other DONTNEED or remap reaches an on-demand linear memory.
  - The module's own memory image (CoW from the `.cwasm`) covers only the
    initial data. A script's data lies beyond it, in grown pages.
- **Huge pages.** Linear memory is never advised `MADV_HUGEPAGE`; only the
  GC heaps are. With THP set to `always`, a 4 KiB-aligned `MAP_FIXED` splits
  a huge page mapping, which the kernel does by itself. Correctness does not
  change.
- **fork** is not used.
- **The last partial page** is read in (`place` maps
  `len / page * page`), so the record needs no zero padding. Bytes after the
  data in the last page (the key table, then arena) are never mapped from
  the file.

## Truncation (SIGBUS)

Mapped ranges live in a fixed array of 256 atomic `(start, end, damaged)`
slots (`vm/sys/unix/ferroscript_file_map.rs`). The array is lock-free and
allocation-free, so the signal handler can read it on any thread, including
one that holds a lock.

On Linux, Wasmtime now also installs its handler for `SIGBUS`. The handler
first asks the registry. For a fault inside a registered range it:

1. maps an anonymous zero page over the faulting page with `mmap`, which is
   async-signal-safe;
2. marks the range damaged and counts the fault;
3. returns, so the access is retried.

Any other `SIGBUS` goes through Wasmtime's usual logic and is then delegated
to the previously installed handler: Rust's stack-overflow handler, or
`SIG_DFL`, as before.

"Failing cleanly", by who touched the page:

- **Wasm code.** A load or store reads zeros, and execution continues inside
  the sandbox.
- **Host code.** Validation, relocation, `memory.data()` readers and any
  thread: the same zero page, no crash. The GC never scans linear memory.
- **Detection.** Either way the memory is damaged:
  - `Memory::ferroscript_file_map_damaged` and `placed_data::intact` report
    it, and `wasmtime::ferroscript_file_map_faults()` counts it.
  - The link calls `intact` after validating the placed bytes and before the
    guest runs, so a damaged script fails with an error at link.
  - The page runner should check `intact` again after the page's scripts,
    and fail the page (the store is poisoned).
- **Two threads faulting the same page at once.** Both map zero pages, and a
  write made between the two maps can be lost. Only a damaged range can be
  affected, and its data is already wrong.

`placed_data_sigbus_chains_to_an_earlier_handler` (library, in a child
process) checks the order:

1. An embedder `SIGBUS` handler is installed before the first engine.
2. A truncated mapped range is still repaired, and its handler is never
   called.
3. A `SIGBUS` from a file mapping of the embedder's own reaches that handler.

An embedder's crash handler (a browser's) must leave Wasmtime's `SIGBUS` and
`SIGSEGV` handling first:

- If it installs after Wasmtime, it calls the previous handler first, the
  same requirement Wasmtime already has for `SIGSEGV`.
- If it installs before Wasmtime, Wasmtime delegates faults that are not its
  own to it.

The mapped runtime `.cwasm` images have the same exposure, and this does not
cover them. A zero page is wrong for code: executing zeros on x86-64 is not
a trap. Covering them would need either:

- the handler to map a page of trapping instructions, plus Wasmtime's trap
  lookup to treat a damaged code range as a trap; or
- reading small images instead of mapping them.

The test `placed_data_survives_a_truncated_file` (library) truncates a mapped
file. The host and a Wasm load then read zeros, the process survives, and
`intact` fails.

The same case was run end to end on the experiment branch:

1. A 400 KB script (424 KiB mapped) busy-waits for 800 ms, then calls 4,000
   lazy functions.
2. Its warm run's `.lazy-link` file is truncated to 8 KiB 350 ms in.
3. The process exits with status 1 and `error: the script's cache file was
   truncated while mapped`. There is no SIGBUS crash.

## Trust model and validation

- **The CLI's cache.** It is private: the directory is 0700 and its files
  0600. Entries are published by rename and evicted by unlink, never written
  in place.
- **The read path today.** `FileStore::read` is a plain read, and the checks
  are structural: lazy sites, `script_record::validate`, tier 0
  `Data::validate`. They stay structural, done over the placed or mapped
  bytes before the guest runs, plus the header's length check
  (`data_at + data_len == size`).
- **No SHA-256 over the data.** It costs 1.8 ms per 4.7 MB on this host,
  half of what the mapping saves.
- **A page not yet written.** It shows the file's current contents, so an
  in-place modification by another process would be visible to the guest.
  The mapped `.cwasm` code already depends on the same property.
- **An embedder whose cache is shared or less trusted** must keep the switch
  off (`placed_data::set_default(false)` or `FERROSCRIPT_MAP_PLACED_DATA=0`),
  or verify the file out of band.

## Switch

- `FERROSCRIPT_MAP_PLACED_DATA=0` or `1` overrides the default.
- The default is off for the library and on in the CLI (`src/main.rs`).
- `FERROSCRIPT_TIMINGS=1` prints `placed data: mapped N bytes, read M`, or
  `read N bytes (reason)`.

## Measured (experiment branch `exp/cow-map`)

The caller lives in the compiler agent's code. The experiment branch wires
one in so the change can be measured, not for landing:

- `restore_file` leaves the data in the file;
- `link_independent_script` calls `place`, then validates over the placed
  bytes, then calls `intact`.

`FERROSCRIPT_EXP_MAP=0` is today's path. `FERROSCRIPT_EXP_MAP=1
FERROSCRIPT_MAP_PLACED_DATA=0` reads straight into linear memory. The
default with `EXP_MAP=1` maps.

**Relocation writes have to change first.** The first measurement mapped,
but saved only 44 faults over the straight read. `tier0::linked::Data::relocate`
rewrites every relocated word even when the value does not change (the
first unit on a page is placed where it was compiled), and that copied 989
of the 1,141 pages. `lazy_script::patch_sites` adds a zero namespace base
the same way (100 pages).

Writing only words that change (relocate) and skipping `base == 0` (sites)
leaves 305 faults in the range:

- the guest's reads 177;
- relocation reads 32;
- the rest.

The measurements below include both changes.

Warm page, 50 runs per row, second pass (the first pass agrees except for
one noisy base row):

| Path | Minor faults | User ms | Sys ms | Wall ms (median) | Peak RssAnon | Peak RssFile | Peak sum |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Today (buffer, copy) | 6,070 | 17.7 | 12.0 | 29.8 | 30,876 KiB | 33,600 KiB | 64,448 KiB |
| Read straight into memory | 4,929 | 16.3 | 10.9 | 27.5 | 26,316 KiB | 33,736 KiB | 60,028 KiB |
| Mapped copy-on-write | 4,097 | 16.6 | 9.6 | 26.4 | 22,828 KiB | 37,408 KiB | 60,128 KiB |

Mapping against today:

- **Faults:** −1,973.
- **System time:** −2.4 ms.
- **Wall time:** −3.4 ms median (−11%).
- **Peak anonymous memory:** −8.0 MiB.
- **File-backed memory:** +3.7 MiB.
- **Peak sum:** −4.3 MiB.

Every warm run follows another, so the record is in the page cache. Its
clean pages are counted in each process's RssFile but are one copy in the
page cache, shared with any other process mapping the same record.

Other runs:

- **Burst** (`app-objects-i1`, data 6.7 KB, so read): 2,498 against 2,491
  faults, wall 31.4 against 31.1 ms. Unchanged.
- **Cold page** (three each): 1.93-2.04 s against 2.00-2.03 s. Unchanged:
  the cold path compiles.
- **Long run** (`tooling-acorn.long.js`, 680 KB mapped): 6.1-6.5 s either
  way. The host was noisy, and there is no difference beyond it.

## Checking a placed record: what runs where

A lazy script's record (`fslazy2`) restored from its cache file is checked in
two places, before the guest runs either way.

- **At restore**, the checks that cost nothing per relocation:
  - the header, the size and the source-bound identity;
  - the tier 0 directory's count against the descriptors, and its bounds;
  - each lazy site's id against the descriptor count;
  - the script record's consistency.

  An obviously bad record is a miss: the script compiles.
- **At link**, `tier0::linked::Data::plan` walks the relocation section once,
  before memory is grown or data placed.
  - It checks every run's kind and addresses against the data's length.
  - It returns only the runs that change words; `apply` applies them after
    placement.
  - A failure leaves the store unchanged. The record's `.lazy-link` file is
    unlinked (only that file; a process that has it open or mapped keeps its
    inode), and the run reports the error. The next run compiles the script
    and writes a new record. The script does not fall back to compiling in
    the same run: the link happens after the run path has chosen the cached
    unit.

**Trust model.** The cache directory is private (0700, owned by the user).
Files are 0600 with one link and are replaced by rename, never written in
place. Each record carries, and is named by, a SHA-256 identity bound to its
source. So a record that fails these checks comes from disk corruption or
from a process running as the same user, which could equally write a record
that passes them. The checks are a clean-fallback mechanism, not a security
boundary. A "validated" marker would add nothing: whoever can tamper with
the record can forge the marker.

**Nothing unvalidated reaches the interpreter or native code as a host
hazard.**

- Every write the host makes into linear memory goes through checked
  accesses: relocations through `plan`'s bounds, sites, directory entries and
  names through checked slices. A bad offset is an error, never an
  out-of-bounds host access.
- The words the interpreter reads from placed data are either covered by a
  check that runs before the guest does (directory entries, lazy-site ids
  against the namespace, relocated pointers and code indices) or are
  ordinary data in the sandboxed linear memory: bytecode operands, constants,
  strings. The worst case for those is a trap or wrong output for that
  script, not a host fault.
