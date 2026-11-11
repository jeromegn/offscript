# Cheaper Wasm GC array element access

Strings, arrays and typed arrays in the runtime are Wasm GC arrays, read and
written one element at a time with `array.get`/`array.get_u`/`array.set`.
These changes are in the vendored Wasmtime's lowering
(`vendor/wasmtime-internal-cranelift/src/func_environ/gc.rs`), so they apply
to the runtime module, the interpreter inside it, and compiled units alike.

## 1. No heap-range check after the array bounds check

### What the check was

`array_elem_addr` lowers an element access. With the GC heap's reservation
and guard covering the 32-bit index space (`index_space_slack`, the 64-bit
default: a 4 GiB reservation and a 32 MiB guard, so the slack is 32 MiB), an
earlier local change already replaced upstream's array-size arithmetic with
one check. Per access it emitted:

1. `index < length`, with the length loaded from the object (Wasm-visible,
   `TRAP_ARRAY_OUT_OF_BOUNDS`);
2. in 64-bit arithmetic, `start = array_ref + base_size + index * elem_size`
   and `trapnz(start >> 32)` (`TRAP_GC_HEAP_CORRUPT`);
3. the address: the GC heap base plus the low 32 bits of `start` (or, for a
   constant index whose offset fits the guard, the reference plus that
   constant).

On x64, (2) is `lea`, `shr $32`, `test`, `jne`, and the address in (3) is a
second `lea`.

### What it protected against

Only a corrupt length. For a valid array, `index < length` already implies
`start` is below the array's end, which lies inside the GC heap; the heap's
memory type has 32-bit indices, so its end is at most 4 GiB. Check (2) can
then only fail when the length field is wrong.

It was not what kept accesses inside the sandbox. The address in (3) is
already confined whatever the length says: the heap base plus a value below
4 GiB, plus an element of at most `elem_size <= slack` bytes, stays inside
the reservation and guard (the constant-index form is bounded by the guard
check at compile time, as a struct field is). With the check removed, a
corrupt length makes the access land elsewhere in the GC heap, or fault in
the unmapped part of the reservation (which traps with the access's
`TRAP_GC_HEAP_CORRUPT` code), rather than trap cleanly.

That is the trust model every other GC access already has. A struct field
read or write (`translate_struct_get`/`set`, `BoundsCheck::StaticOffset`) and
`array.len` itself emit no check at all in this configuration: a corrupt
reference stored in any field reaches any offset of the GC heap. The
generational card mark of a reference store (`emit_card_mark`) indexes a
table that covers the whole 32-bit index space, so an address of the form
above stays inside it. Under a misprediction of the index check, the address
is still inside the reservation, as before.

The checks that do stand between a corrupt length and host memory are kept:
`array.copy`/`array.fill` and the array initializers check the range against
the GC heap's bound (`emit_defensive_array_bounds_check`), once per
operation, because `memmove`/`memset` run in the host, where a fault is not a
trap.

### The change

Under `index_space_slack`, `array_elem_addr` computes the element offset as
`array_ref + base_size + index * elem_size` in wrapping 32-bit arithmetic,
zero-extends it and adds the heap base, with no check. For a valid array the
32-bit sum is exact (it does not wrap, by the argument above). On x64 the sum
is one 32-bit `lea`, which zero-extends for free, and the load uses
`(heap_base, offset)` addressing. `FERROSCRIPT_GC_ADDRESS_CHECK=1` restores
the check (the compile caches do not key on it: give each setting its own
`FERROSCRIPT_CACHE_DIR`). Configurations without the guard (32-bit hosts,
`signals_based_traps` off, small reservations) keep upstream's path.

### Measured

Release CLIs of main `e282d436` without and with the change, 2026-11-10.
Instructions are `perf stat -e instructions:u` of each workload's `.n.js`
minus its `.0.js` (shared-bench `wl`; octane-regexp assembled by
`scripts/bench.py`'s `assemble`), with one warmed cache per workload and
binary, pinned to CPU 24. `FERROSCRIPT_GC_ADDRESS_CHECK=1` on the new binary
reproduces the old counts exactly (app-objects, zoo-richards,
octane-regexp).

`fs_text_scan`'s scan loop, instructions per unit (from the runtime's
`.cwasm`): one-byte strings 19 -> 13, two-byte strings 15 -> 11.

| Workload | Before (G) | After (G) | Change |
| --- | ---: | ---: | ---: |
| app-objects | 10.513 | 9.865 | -6.2% |
| app-json | 18.575 | 17.058 | -8.2% |
| app-text | 8.121 | 7.744 | -4.6% |
| app-functional | 13.064 | 12.288 | -5.9% |
| app-mapset | 9.005 | 8.504 | -5.6% |
| tooling-acorn | 10.170 | 9.693 | -4.7% |
| tooling-prettier | 13.404 | 12.854 | -4.1% |
| octane-regexp | 8.112 | 7.428 | -8.4% |
| zoo-richards | 7.831 | 7.245 | -7.5% |
| zoo-raytrace | 8.106 | 7.753 | -4.4% |
| zoo-navier-stokes | 8.609 | 8.036 | -6.7% |
| zoo-richards, interpreter | 28.047 | 27.229 | -2.9% |
| app-objects, interpreter | 20.805 | 19.856 | -4.6% |

Cycles, three alternating runs each, minimum (the host's load average was
about 28, so these are indicative): app-objects 3.27 -> 2.82 G, app-json
6.17 -> 5.83 G, tooling-acorn 4.48 -> 4.11 G, zoo-richards 2.28 -> 2.18 G.

Code and compile cost: the runtime's `.cwasm` 12,400,888 -> 11,692,280 bytes
(-5.7%); compiling the runtime 46.98 -> 44.43 G instructions (-5.4%); a
unit's compile, tooling-acorn 11.66 -> 11.36 G (-2.5%), zoo-richards 1.51 ->
1.47 G (-3.2%).
