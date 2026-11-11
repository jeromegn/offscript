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

## 2. Array lengths of loop-invariant locals, loaded once per loop

### Why Cranelift reloads the length

`translate_array_len` loads the length with `readonly`, a trap code
(`TRAP_GC_HEAP_CORRUPT`) and the array-length alias region. Only loads that
are `readonly`, `notrap` and `can_move` are pure for the egraph
(`inst_predicates::is_pure_for_egraph`), so this one stays where Wasm put it
and LICM never sees it. Alias analysis does merge a second load of the same
length when the first dominates it, but in a loop nothing before the loop
loads it.

Marking it pure would be unsound. Casts that `cast_facts` answers keep the
tested value: in `if ref_test!(data, StringBytes) { let bytes = data as
StringBytes; while .. { bytes[i] } }` the array is the `anyref` SSA value
`data`, and a pure load could be hoisted out of an enclosing loop above the
test, where `data` may be an `i31` or a struct, and fault outside any trap
site (an abort, not a trap).

### The change (at the lowering)

The translator knows what Cranelift does not: by Wasm typing, a local whose
declared type is a subtype of `(ref null array)` holds null or an array at
every point. `local.get` of such a local inside a loop returns, while the
loop header is unsealed, a header parameter. If the SSA builder later finds
that parameter trivial (the local is not changed in the loop), it becomes an
alias of the value the local holds on entry. `gc::hoist_loop_array_lengths`
(run before `FunctionBuilder::finalize`, so the safepoint pass sees the new
use) then loads that array's length once at the end of the loop's preheader,
with the original load's flags, and makes every length load of it in the
loop an alias of that one:

- a non-null value is an array, whose length field lies inside it;
- null reads heap index 12, mapped once the GC heap exists (allocated at
  instantiation for a module that uses it; required: a nonzero
  `gc_heap_initial_size`, 8 MiB in Ferroscript). The value is then unused:
  each access in the loop still checks for null first;
- with a guard-covered heap the address stays inside the reservation for any
  reference;
- an array's length never changes, and a moving collector keeps it, so the
  value stays valid across safepoints in the loop.

A parameter may also be found equal, throughout the loop, to another
parameter of the same header (a local that copies another); the value on
entry is then the argument the preheader passes for that one. (A first
version missed this case and used the header parameter in the preheader; the
interpreter's dispatch loop read a stack slot before it was written. The
CLIF verifier catches it.)

It is applied only where it pays, from measurements of the unrestricted
version: on x64 a single length load per iteration folds into the bounds
check (`cmp 0xc(%rdi),%r10d`), so hoisting it saves no instruction per
iteration and costs one per loop entry plus a register across the loop. Run
on every candidate, it cost +0.3% to +0.8% instructions on app-objects,
app-functional, app-mapset, prettier and raytrace and +0.9% on the
interpreter's zoo-richards (its dispatch loop). So a length is hoisted when
the loop loads it at least twice (`FERROSCRIPT_HOIST_ARRAY_LENGTHS_MIN`,
default 2), and not out of loops of more than 1,024 blocks (the egraph's
`FERROSCRIPT_LICM_MAX_LOOP_BLOCKS`). The pass is off by default and
`FERROSCRIPT_HOIST_ARRAY_LENGTHS=1` turns it on: it gains under 1% (the
table below) and loads the length through a reference that may be null,
relying on the GC heap's first page being readable, which is not worth
carrying by default for that gain. The measurements below were taken with
it on.

`fs_text_scan` loads each length once per iteration, so its loops are
unchanged (13 and 11 instructions per unit). Hoisting them gives `cmp
%esi,%edi` instead of `cmp 0xc(%rsi),%edi`: one load fewer, no instruction
fewer. What remains per unit is the loop bound (`cmp`, `jg`), the bounds
check (`lea`/`add`, `cmp`, `jae`), the address `lea`, the load, compare and
branch, the increment and the back-edge `jmp`; the bounds check can only go
with a range proof (`i <= last` is signed and unrelated to the length), not
by hoisting.

Other header fields: a `ref.test` in a loop loads the header at offset 4 of
a reference that, in the runtime, is nearly always an `anyref` (a local of a
concrete type needs no test). An `anyref` may be an `i31`, so its header load
cannot be speculated before the loop by this argument; nothing was changed.

### Also tried: no rematerialization into loops

The byte loop of `fs_text_scan` recomputes `string.info & 0x1fffffff` on
every unit (`mov`, `and`): the egraph rematerializes `band`/`iadd` with a
constant (`opts/remat.isle`) in each block that uses it, loops included,
which undoes LICM for these values. Not copying them into a loop that does
not contain the original took that loop to 11 instructions per unit, but
cost elsewhere (register pressure): app-objects +0.4%, tooling-acorn +0.5%,
app-functional +0.2%, octane-regexp -1.3%, the runtime's `.cwasm` +0.6%, a
tooling-acorn unit's compile +1.9%. Not kept; a version that skips the copy
only when the operand is not otherwise live in the loop might pay.

### Measured

Release CLI of `af09c7f0` (round 1 merged with main `e3f4289c`) plus this
change, `FERROSCRIPT_HOIST_ARRAY_LENGTHS=0` against the default, same
binary, separate caches; instructions as in round 1.

| Workload | Off (G) | On (G) | Change |
| --- | ---: | ---: | ---: |
| app-objects | 9.8586 | 9.8582 | -0.00% |
| app-json | 17.0608 | 17.0692 | +0.05% |
| app-text | 7.7380 | 7.7231 | -0.19% |
| app-functional | 12.3170 | 12.3164 | -0.00% |
| app-mapset | 8.5043 | 8.4885 | -0.19% |
| tooling-acorn | 9.5421 | 9.5408 | -0.01% |
| tooling-prettier | 12.9057 | 12.9031 | -0.02% |
| octane-regexp | 7.4279 | 7.3529 | -1.01% |
| zoo-richards | 7.2449 | 7.2448 | -0.00% |
| zoo-raytrace | 7.6963 | 7.6963 | 0.00% |
| zoo-navier-stokes | 8.0356 | 8.0522 | +0.21% |
| zoo-richards, interpreter | 27.2286 | 27.2286 | 0.00% |
| app-objects, interpreter | 19.8190 | 19.8309 | +0.06% |

Runtime `.cwasm` 11,792,256 -> 11,796,352 bytes (+0.03%); runtime compile
44.68 -> 44.71 G instructions; a tooling-acorn unit's compile 11.415 ->
11.425 G (+0.1%). Cycles were not compared: the differences are below this
host's noise.

## 3. A bulk search over a GC array range

### What the runtime calls

Two runtime functions (`vendor/jawsm/src/wasm.rs`) define the primitive:

```
fs_units_index_of_u8(units: StringBytes, code: i32, start: i32, end: i32) -> i32
fs_units_index_of_u16(units: StringChars, code: i32, start: i32, end: i32) -> i32
```

Each returns the first index in `[max(start, 0), min(end, len(units)))`
whose unit is `code`, or -1, and traps only on a null array. Their bodies are
the plain loop and remain the reference semantics: a module without a name
section, `FERROSCRIPT_ARRAY_SEARCH=0`, or a call through a reference runs
them. The single-unit search `fs_text_scan` (the first-unit scan of
`fs_string_index_of`, which serves `indexOf` and `includes`, and the scans
of `String_split` and `fs_uri_decode`) now calls them for a heap
string's units; a literal's linear-memory units keep their loop. Nothing else
in the runtime was changed (one commit, functions `fs_text_scan`,
`fs_units_index_of_u8`, `fs_units_index_of_u16`). Other searches (typed
arrays, `split` with longer separators, multi-unit needles past the first
unit) can adopt the same two functions.

### What the compiler does with a call

`FuncEnvironment::translate_ferroscript_array_search`
(`vendor/wasmtime-internal-cranelift/src/func_environ.rs`) replaces a direct
call to either function when the callee is the module's function of that
name (name section, recorded by `wasmtime-environ`'s name parser) or an
import `func/NAME` (a unit importing the runtime's), and its signature is
`(ref null? $a, i32, i32, i32) -> i32` with `$a` an array of `i8` (`i16`):

1. the array's null check and length load (as `array.len`);
2. the clamped range; an empty range, or a `code` outside the element's
   range, gives -1 without searching;
3. a range shorter than `FERROSCRIPT_ARRAY_SEARCH_MIN` (default 16)
   elements calls the function itself (Wasmtime inlines it);
4. a longer one calls a new Wasmtime builtin, `array_index_of_u8` or
   `array_index_of_u16`, with the first element's native address (heap base
   plus the 32-bit element offset, exact because the range is in bounds),
   the unit and the count. The host runs `memchr::memchr` (`memchr` 2.8.3
   was already in Cargo.lock) or, for 16-bit units, an SSE2 compare of 32
   units per step (scalar off x86-64), and returns the index or the count.
   Nothing allocates or collects during the call, so the address stays
   valid.

The embedder provides nothing: the builtins are part of Wasmtime's builtin
table, like `memory_fill`. The pre-translation cache's function fingerprint
includes whether a callee is one of the two functions, since calls to it
translate differently.

### The threshold

Per `s.indexOf('y')` call on `'x' * L + 'y'` (heap strings), same binary,
host path forced (`FERROSCRIPT_ARRAY_SEARCH_MIN=1`) against the loop forced:

| L | One-byte, loop | One-byte, host | Two-byte, loop | Two-byte, host |
| ---: | ---: | ---: | ---: | ---: |
| 4 | 630 | 673 | 639 | 667 |
| 8 | 670 | 697 | 683 | 653 |
| 12 | 710 | 721 | 727 | 677 |
| 16 | 750 | 663 | 771 | 663 |
| 32 | 910 | 670 | 947 | 660 |
| 128 | 1,870 | 692 | 2,003 | 711 |
| 1,000 | 10,590 | 797 | 11,595 | 1,180 |

(instructions per call, `indexOf`'s dispatch included). The inlined loop
costs 10 (one-byte) and 11 (two-byte) instructions per unit; the crossing,
the builtin's entry and `memchr`'s setup about 70. `memchr` below 16 bytes
takes a scalar path (the one-byte host column rises to L = 12 and then drops).
In cycles, on a quiet moment of this shared host (minimum of five), the host
path stayed at about 125 cycles per call from L = 24 to 64, while the loop
took 167 at L = 24 and 286 at L = 64; below 24 the cycle counts were too
noisy to rank. The threshold is 16: the instruction crossover for one-byte
units, past it for two-byte ones, and below the cycle crossover.

### Measured

Sweep rows (`bench/sweep/builtins.py`, instructions per operation), release
CLIs: `e282d436` (main before these rounds), round 2 (`d6ee992c`), and round
3 on main `b2a386e2` with `FERROSCRIPT_ARRAY_SEARCH=0` and with the default:

| Row | e282d436 | Round 2 | Round 3, off | Round 3 | V8 jitless |
| --- | ---: | ---: | ---: | ---: | ---: |
| `string.long-indexOf/10k` | 190,889 | 130,844 | 120,857 | 2,129 | 697 |
| `string.indexOf/ascii` | 1,248 | 1,231 | 1,231 | 1,231 | 478 |
| `string.indexOf/twobyte` | 916 | 906 | 906 | 906 | 478 |
| `string.includes/ascii` | 1,045 | 1,030 | 1,030 | 1,030 | 550 |
| `string.includes/twobyte` | 749 | 740 | 740 | 740 | 633 |

The short rows search 43-character string literals, which live in linear
memory and never reach the GC-array path; `long-indexOf/10k`'s remaining
2,129 instructions are `indexOf`'s fixed cost (about 590) and one call that
scans 10,000 bytes.

Workloads (instructions, N minus 0, same binary off -> on): app-text 7.7370
-> 7.6476 G (-1.16%), interpreter-only app-text 14.984 -> 14.895 G (-0.60%);
app-objects, app-json, app-functional, app-mapset, tooling-acorn,
tooling-prettier, octane-regexp, zoo-richards, zoo-raytrace and
zoo-navier-stokes unchanged (within 0.002%), interpreter-only zoo-richards
and app-objects unchanged. Runtime `.cwasm` +136 bytes; runtime compile
44.36 -> 44.37 G instructions; unit compiles unchanged.
