# Where the time goes (2026-11-11, measurement only)

Release CLI of `c8feeeee` (main `9477dbff` plus the x64 load rule). Tools in
the session scratchpad (`prof/opprof.py`, `prof/comp.py`).

## 1. The interpreter by bytecode

Method: `perf record -j any,u -e cycles:u` (branch stacks), interpreter-only
(`FERROSCRIPT_TIER_THRESHOLD=inf run --tiered`). Each stack is walked oldest
to newest; `fs_tier0_loop`'s dispatch jump names the opcode whose handler runs
until the next dispatch, helpers included. A sample is charged to the opcode
current at its newest branch; instructions in the ranges between branches to
the opcode current then. Samples with no dispatch in their last 16 branches
cannot be attributed (deep or long helper work, and the loop's own entry and
exit). cyc/op uses the run's total cycles and the dispatch count implied by
the profile (about 117-134 instructions per dispatch).

zoo-richards (6.65 G cycles, about 227 M dispatches; 70% of samples attributed):

| Opcode | Cycles | Dispatches | ins/op | cyc/op | Where |
| --- | ---: | ---: | ---: | ---: | --- |
| Get | 26.8% | 25.3% | 76 | 31 | handler 69%, fs_read_named_property_at 24%, fs_read_other_shape_at 7% |
| PutNamed | 7.9% | 5.0% | 72 | 47 | fs_try_compact_assignment 55%, set_property_value 39% |
| Return | 6.5% | 4.3% | 72 | 44 | handler 73%, fs_tier0_pop 27% |
| LooseEqual | 4.0% | 3.5% | 72 | 33 | loose_equal 53%, handler 47% |
| LooseNotEqual | 3.8% | 2.6% | 89 | 42 | handler 61%, loose_equal 27%, loose_not_equal 12% |
| TailCall | 3.7% | 2.3% | 91 | 47 | handler 100% |
| This | 3.4% | 22.0% | 25 | 5 | handler |
| Call | 2.8% | 1.7% | 82 | 47 | handler 92%, fs_tier0_receiver 8% |
| ReadCached | 2.3% | 2.8% | 63 | 24 | fs_tier0_read_cached 59% |
| Load | 2.1% | 7.1% | 33 | 9 | handler |
| JumpFalse | 1.4% | 5.9% | 28 | 7 | handler |
| Number | 1.1% | 1.6% | 43 | 20 | handler 56%, new_number 44% |
| BitAnd | 1.0% | 0.7% | 58 | 41 | fs_bit_and 71% |
| GetKey | 0.6% | 0.6% | 95 | 32 | get_property_or_array_value 54% |
| Jump | 0.6% | 4.0% | 26 | 5 | handler |

Not attributed: 29.6% of samples, of which `fs_tier0_loop` itself 20.7%
(its entry, frame initialization and exit on every JS call: the giant
function is re-entered per call, with its prologue spilling some twenty
slots), `fs_tier0_init` 5.3%, `fs_tier0_push` 1.6%.

tooling-acorn (9.12 G cycles, 57% attributed): Get 17.1% (17.6% of
dispatches, 76 ins, 36 cyc), Call 6.5% (105 ins, 51 cyc), Load 4.1%, Return
3.5% (48 cyc), JumpFalse 2.8%, This 2.7%, Number 2.6%, PutNamed 2.3% (51
cyc), Equal 1.7%, ReadSlot 1.3%, Store 1.2%; not attributed 42.7%:
`fs_tier0_loop` 12.6%, GC (`drain` 5.4%, `slide_popcnt` 3.2%),
`fs_tier0_init` 3.7%.

app-objects (5.06 G cycles, 53% attributed): Get 6.8%, Call 5.0% (119 ins),
GetKey 4.3%, Number 3.2%, Load 3.1% (12.7% of dispatches), ReadVarSlot 2.7%
(10.5%), Store 2.5% (16.4%), DefineNamed 2.2%, Add 2.0%, Rem 2.0% (mod_op
80%), Return 1.8%, PutKey 1.5%; not attributed 47.4%: `fs_tier0_loop`
10.3%, GC 3.8%, string and for-in helpers.

Reading:

- **JS calls and returns** are the largest structural cost: Call, TailCall,
  Return and PutNamed-with-setter run 44-51 cycles each, and the loop's own
  re-entry per call (`fs_tier0_loop` entry and exit, `fs_tier0_init`,
  push/pop) is another 20-30% of richards' interpreter cycles that cannot be
  charged to an opcode. Each JS call starts a fresh activation of an
  8-14k-instruction function.
- **Get** is a quarter of richards and a sixth of acorn, at 31-36 cycles: two
  thirds in the handler body (inline-cache checks, operand decode, the
  register-table reads), a third in `fs_read_named_property_at`.
- **Register moves** (This, Load, Store, ReadVarSlot: 30-45% of dispatches)
  are cheap per op (5-9 cycles) but frequent: anyref-table accesses with
  bounds checks; fusing them into their consumers would remove dispatches.
- **Generic paths**: LooseEqual/LooseNotEqual through `loose_equal` (8% of
  richards), `mod_op`, `new_number` boxing.
- **GC**: 4-9% of interpreter samples (acorn, app-objects).

## 2. A warm page and a warm burst, by component

Warm page: `/data/ferro-agents/shared-bench/page.js`, `run --tiered`, warm
cache, default threshold and `FERROSCRIPT_TIER_THRESHOLD=10000` (no
difference: nothing tiers up in this run): 40.6 ms wall, 241 M
instructions, 23.2 ms user and **16.8 ms system** CPU per run, **8,231 minor
page faults**. User cycles (25 sampled runs, all threads):

| Component | Share of user cycles |
| --- | ---: |
| runtime helpers and built-ins (Wasm) | 14% |
| deserializing and linking prepared data (postcard, `lazy::decode`, `linked::Data::validate`/`relocate`, linking) | 13-14% |
| hashing (`script_identity`, sha256) | 10% |
| other host code on the guest thread, unknown | 15% |
| jemalloc background thread | 7% |
| GC | 6% |
| regex engine (Wasm) | 5% |
| interpreter | 5% |
| dynamic loader and process start (main thread) | 4-5% |
| other main-thread work | 7% |
| memmove and allocator | 5-6% |
| parsing (oxc) | 2.5% |
| preparation thread | 3% |
| wasmtime instantiation and type registry | 2% |

Warm burst (`app-objects-i1.n.js`, `run --tiered`, warm cache): 42.1 ms
wall, 36.8 ms user and 11.3 ms system, 4,784 minor faults. User cycles:
runtime helpers and built-ins 29%, **tier-up workers 21%** (on a warm cache:
rayon workers spin-waiting about a sixth of that, rebuilding the unit's WAT
(`WatModule::get_function_key_any`, `unit_baseline_from`), Cranelift),
interpreter 13%, GC 6%, jemalloc background thread 6%, start-up 3-5%.

Reducible, with rough ceilings:

1. **Kernel time, page faults**: 42% of a warm page's CPU time (8,231 faults)
   and 23% of a burst's. Pre-faulting or reusing mappings (GC heap initial
   pages, the runtime image, allocator arenas) or a smaller initial footprint:
   perhaps a third to half of it, 15-20% of page CPU.
2. **Hashing and prepared-data deserialization**: 23-24% of page user
   cycles. Identity by a cheaper key (size and modification time, or a hash
   stored with the prepared data) and validating/relocating less: perhaps
   half, 10-12%.
3. **Tier-up work on a warm cache**: 21% of a burst's user cycles; cached
   tier-up results not rebuilt from WAT, and workers that block instead of
   spinning: most of it.
   (Also: the jemalloc background thread, 6-7%, is idle-purging work a
   40 ms process does not need.)

## Ranked view

1. Interpreter JS call and return: per-call re-entry of `fs_tier0_loop` plus
   the Call/Return handlers, 20-30% of interpreted richards and 15-20% of
   acorn. Handling calls inside one loop activation (an interpreter-managed
   frame stack instead of a recursive call per JS call) would remove the
   giant prologue/epilogue and the init per call; ceiling perhaps 10-20% of
   interpreter time.
2. Page and burst start-up: kernel time (page faults) 23-42% of CPU,
   hashing and deserialization 23% of a page's user cycles, warm tier-up
   rebuild 21% of a burst's: together the largest wins for page-like runs,
   and mostly outside generated code.
3. Get (17-27% of interpreter cycles) and the register-move ops: fusion
   (This+Get, Load/Store into consumers) and a leaner inline-cache path;
   perhaps 5-10% of interpreter time.
4. Generic equality and arithmetic paths in the interpreter, and GC: a few
   percent each.
