# Self-hosted dynamic compiler in Ring 0 (`compiler.cwasm`)

A unikernel guest compiles its own dynamic code. The host does no compiling
once the VM starts. This covers `eval`, direct `eval` in closures,
`new Function`, `AsyncFunction` and `GeneratorFunction`, and `--tiered`
Tier-0 → Cranelift tier-up. All of it runs inside the Ring-0 guest with
`host_cap_flags = 0`, no host `DynamicCompilerBackend`, 0 `HC_HOST_CALL`s,
and exactly one VM exit (`HC_DONE`) per run.

The compiler is Offscript's own frontend plus Wasmtime's Cranelift
cross-compiler for `x86_64-unknown-none`, built for `wasm32-wasip1`. The
host precompiles it once into `compiler.cwasm` and maps it read-only into
Slot 0. A guest instantiates it only on its first dynamic compile. Until
then, a VM that has it mapped behaves exactly like one with host-backed
dynamic compilation, down to the dirty page.

## Architecture

```text
 host (once per image)                       guest (Ring 0, per VM)
 ─────────────────────                       ──────────────────────
 crates/unikernel-compiler-wasm              runtime `fs_dynamic_compiler`
   └ cargo build --target wasm32-wasip1         │ (installed by enable_dynamic at L0)
 compiler.wasm (51 MiB)                         ▼
   └ precompile_compiler_cwasm               host_dynamic_rpc / fetch_script_source
     (guest Engine Tunables, name section    (crates/unikernel-host/src/dynamic.rs)
      stripped, cached by SHA-256)              │ first use: SelfHostedCompiler::instantiate
 compiler.cwasm (96 MiB) ──┐                    │   Module::deserialize_raw(Slot 0 slice)
 runtime seed (3.5 MiB) ───┤ Slot 0 (RO)        │   own Store, WASI shims, compiler_init,
                           │                    │   compiler_seed_runtime, lazy descriptors
 UnikernelImage::          │                    ▼
   with_self_hosted_compiler                 compiler_compile(req) → same wire response
   (patches the guest's .rodata record           the host backend sends (ACTION_*)
    OFFSCRIPT_SELF_HOSTED_COMPILER)             │
                                                ▼
                                             unit .cwasm → Ring0CodeMemory → deserialize_raw
```

- **Wire protocol.** The compiler speaks the host protocol
  (`HOST_OP_DYNAMIC_COMPILE` with its sub-kinds, `_RELEASE`,
  `_SCRIPT_SOURCE`). The same `OffscriptDynamicBackend` code runs on both
  sides. `handle_call` / `reset_state` are inherent methods, and the
  `DynamicCompilerBackend` trait impl only delegates to them. The guest
  swaps `HC_HOST_CALL` for a call into the compiler instance, and the rest
  of the guest path (name resync, arena, Tier-0 data, unit cwasm) is
  unchanged.
- **Exports** (`crates/unikernel-compiler-wasm/src/exports.rs`):
  - `compiler_init(gc_heap_initial_bytes, guest_flags, eval_tier_threshold)`
  - `compiler_alloc(len)` / `compiler_free(ptr, len)`
  - `compiler_seed_runtime(manifest, wasm)`
  - `compiler_set_lazy_descriptors(ptr, len)`
  - `compiler_reset_session()`
  - `compiler_compile(req_ptr, req_len) -> u64`, which returns
    `ptr | len << 32`. Its request is a 32-byte header (`op`, `flags`,
    `arg0..2`) followed by the payload; script-source requests use this
    same export with op `0x0503`.
  - `compiler_status()`
- **Engine.** `unikernel_precompile_engine` matches the guest's `Engine`:
  - same Tunables;
  - target `x86_64-unknown-none` with the Cranelift CPU flags;
  - `Inlining::Yes`;
  - the fixed GC heap layout.

  `guest_flags` carries the guest's `FLAG_LEGACY_GC_LAYOUT` and
  `FLAG_NO_INLINING`, so A/B guests still get matching units. Wasm32 adds
  `parallel_compilation(false)`.
- **Separate Store.** The compiler gets its own `Store` on the guest's
  `Engine`, so it shares the already-monomorphized host code, gets a fresh
  Wasm stack limit, and has no GC heap (it uses no GC types). Its WASI
  imports are in-guest shims:
  - `fd_write` keeps a 2 KiB stderr tail for error reports;
  - `random_get` is xorshift (hash seeds only);
  - `clock_time_get` reads the TSC;
  - everything else fails with `EBADF` / `ENOSYS`.

  The compiler lives in Slot 3, so L0 restores and `reset_to_template` roll
  it back together with the program. It needs no session reset across
  turns: the guest's existing full name resync covers a restored compiler.
- **Runtime seed.** Without the seed, the compiler would rebuild the script
  runtime inside the guest (1.5 s and ~190 MiB when measured with host
  Wasmtime). Instead, the host stores the runtime manifest and Wasm it
  already built (`runtime-v*-script-*.{manifest,wasm}`) as a seed in
  Slot 0, and the compiler links units against exactly the runtime the
  guest runs.
- **Lazy / tiered programs.** `encode_lazy_descriptors` writes the main
  program's scripts (identity and text) plus `lazy::encode`.
  `append_lazy_descriptors` appends that as a trailer to the Slot 1 unit
  (`… descriptors, len: u64, "FSLAZYD1"`). Wasmtime ignores bytes after
  the ELF, and the guest hands the trailer to
  `compiler_set_lazy_descriptors`.

### Cross-target identity fixes

Three pieces of a 64-bit host's runtime identity did not reproduce on
wasm32:

| Identity | Problem | Fix |
|---|---|---|
| `wasm_check` | `foldhash` output is not portable across targets | The seed re-keys it; Slot 0's SHA-256 covers the bytes |
| `units::fingerprint` | Hashed a `usize` data offset (4 bytes on wasm32) | Now hashes it as `u64`. Identical bytes on 64-bit hosts, so existing caches stay valid |
| `option_bits` | `web-crypto` / `web-compression` are part of it | The compiler crate enables both features, so its installers match the host's runtime |

`script_identity` (FNV) was already portable.

### Wasm32 port of the compiler

These are `cfg` changes only; native builds are unchanged.

- **`src/` cfg guards:**
  - stand-ins for the runtime cache `FileStore`;
  - read-based `CacheView` / `placed_data`;
  - no preparation reaper thread;
  - inline `compiler_dispatch`;
  - `unikernel_dynamic` also builds for wasm32.
- **Wasmtime:** uses `custom-virtual-memory`; the compiler crate stubs the
  `wasmtime_*` platform symbols (`src/platform.rs`).
- **zstd:** API-compatible `stubs/zstd`, since there's no WASI C toolchain;
  compression never runs while compiling.
- **Wasmtime fork:** the compiler builds against a worktree of the fork at
  the same commit as the main checkout (cdb1774207, branch
  `offscript/wasm32-host`, local commit 1d21e60ff3). It adds one change:
  `CARD_TABLE_BYTES` is computed in `u64`, because `1usize << 32` overflows
  on wasm32. Fold that into the fork to drop the separate path.

## Sizes

| Artifact | Size |
|---|---|
| `compiler.wasm` | 50.6 MiB: code 26.0, data 15.3, name 9.2 |
| `compiler.cwasm` (name section stripped) | **96.3 MiB**: `.text` 63.0, `.rodata.wasm` 15.3, addrmap 9.0, traps 3.3, `.eh_frame` 2.3, symbols 2.5 |
| … with the name section | 110.5 MiB |
| Runtime seed (manifest + Wasm) | 3.5 MiB |
| Slot 0 (2 MiB-rounded) | 18 MiB → **118 MiB** |
| Guest ELF RX `PT_LOAD` | 0x1ea4bf (unchanged, < 2 MiB) |
| Host precompile of `compiler.cwasm` | 38 s, cached by input SHA-256 (one entry kept) |

Slot 0 is mapped read-only and shared by every VM of an image. Its pages
are host-resident once per image; a VM pays only stage-2 faults on the
pages it executes.

Wasm code by crate:

| Crate | Size | Share |
|---|---|---|
| `cranelift_codegen` | 5.2 MiB | 20% |
| `core` | 3.5 MiB | 14% |
| `offscript` | 3.4 MiB | 13% |
| `alloc` | 1.9 MiB | |
| `cranelift_assembler_x64` | 1.5 MiB | |
| `wasmparser` | 1.1 MiB | |
| `oxc_ast_visit` | 1.1 MiB | |

## Latency and memory

All numbers are from `tests/self_hosted_compiler.rs` with
`OFFSCRIPT_AGENT_TEST_OPTIMIZED=1`, on a 7950X running Linux 7.3, with
256 MiB Slot 3 and a 2 MiB initial GC heap. Times are measured in JS with
`performance.now()`.

| Step | Cold: first VM from L0 | Warm: after `reset_to_template` |
|---|---|---|
| 1st dynamic call: instantiate the compiler (deserialize, copy 15 MiB data, seed) + literal `eval("7")` | 35.7 ms | 11.0–11.3 ms |
| Tier-0 `eval` (`[1,2,3].map(…)`) | 4.3 ms | 2.5 ms |
| `new Function(…)` (Tier-0 eval data) | 0.43 ms | 0.15 ms |
| 1st full Cranelift compile (`let q = 40; q + 2`), incl. building the compiler's runtime view | 26.3 ms | 20.6–21.1 ms |
| Steady-state full Cranelift compile | 2.1 ms | 2.0 ms |

- **Steady-state compile** (2 ms) is in line with the native host backend
  (1–5 ms per dynamic unit). The same compiler running on host Wasmtime
  takes 0.04–1.6 ms per Tier-0 request and 21 ms for its first full
  compile.
- **Tier-up** (`hotAccum` × 10 000, threshold 2): 358 M call cycles, against
  476 M with every call left in Tier-0 (threshold `u32::MAX`). Both runs give
  identical output with 0 host calls.

Memory per run (Slot 3):

| Program | Dirty | Guest heap HWM |
|---|---|---|
| No dynamic code, dynamic compilation disabled | 1328 KiB | 4272 KiB |
| No dynamic code, host-backed dynamic (`HOST_CAP_DYNAMIC`) | 1336 KiB | 4272 KiB |
| No dynamic code, `compiler.cwasm` mapped | **1336 KiB** | 4272 KiB |
| `eval` / `Function` used (compiler instantiated) | 26.3 MiB | 31.1 MiB |

- **Unused compiler:** mapping it adds **0 dirty pages and 0 heap** against
  the kernel with the same `eval` surface. The 8 KiB against the
  dynamic-disabled kernel is what enabling `eval` at all costs: the runtime
  takes a different path once `fs_dynamic_compiler` is set at L0.
- **Compiler in use:** its linear memory is 15.3 MiB of data segments
  copied at instantiation (`memory_init_cow(false)` in Ring 0), growing to
  21–24 MiB.
- **Reset:** `reset_to_template` after an eval turn restores about 6 570
  pages in 3.6–4.9 ms. 128 MiB of Slot 3 would be enough for this workload.

## Limitations and follow-ups

- **`Function.prototype.toString`** returns `[native code]` without
  `HOST_CAP_SYNC_CALL`. This affects static functions and dynamic ones
  alike. The `offscript:js script_source` shim
  (`crates/unikernel-host/src/offscript_shims.rs`) returns -1 before it
  reaches `dynamic::fetch_script_source`, which would ask the compiler.
  - **Fix:** call `fetch_script_source` when `HOST_CAP_SYNC_CALL` is off.
    That file is outside this track, so the fix isn't applied here.
  - **Static source text** would also need to be shipped to the guest, as
    the lazy trailer already does for `--tiered` programs.
- **Dynamic `import()` of files and JSON modules** needs a module source.
  The guest has no file system: the compiler's WASI `path_open` fails, so
  `ModuleLoad` answers the module-load failure the program sees as
  "Cannot find/load module …". Module sources compiled in memory, from
  `eval` or `Function`, are unaffected. Serving module files needs the
  guest to ship them, for example as a Slot 0 archive the WASI shims read.
- **`ControlPage::compiler_cwasm_{gpa,len}`** are reserved in the ABI, but
  `populate_slot0_control` (`crates/unikernel-vmm/src/lib.rs`) doesn't fill
  them yet. Meanwhile, `with_self_hosted_compiler` patches the guest's
  64-byte-aligned `.rodata` record `OFFSCRIPT_SELF_HOSTED_COMPILER` (magic
  `FSBM4\0COMPILER\1\0`), found by scanning Slot 0. The guest prefers the
  ControlPage fields once they're non-zero, so the follow-up is three lines
  in `populate_slot0_control`.
- **Per-turn warm-up (≈31 ms)** repeats after every `reset_to_template`,
  because L0 doesn't contain an instantiated compiler: instantiation is
  11 ms and building the runtime view 19 ms. Instantiating and warming the
  compiler before capturing an L1 layer would make the first dynamic call
  cost a steady-state compile (≈2 ms). The price is ≈25 MiB more template
  memory, worth it only for tenants that use `eval`.
- **Size.** Offscript asks Wasmtime for `all-arch`, so `compiler.wasm`
  carries s390x, aarch64, riscv64 and Pulley backends: 2.6 MiB of Wasm
  code, about 6 MiB of `.text`. Making `all-arch` conditional on
  `not(target_arch = "wasm32")` in the root `Cargo.toml` would drop them.
  The 15 MiB data section, copied at every instantiation, is Offscript's
  embedded assets (preludes, type definitions, Intl data). Splitting off
  what compilation never reads would cut both Slot 0 and the instantiation
  cost.
- **Engine match.** The compiler's Cranelift and the guest's Wasmtime must
  come from the same fork commit. `deserialize_raw` checks the engine
  section and rejects a mismatch.

## Reproducing

```sh
(cd crates/unikernel && OFFSCRIPT_AGENT_TEST_OPTIMIZED=1 ../../scripts/agent-cargo.sh build --target x86_64-unknown-none)
scripts/agent-cargo.sh build --lib --features unikernel-vm   # helper rlib for test fixtures
(cd crates/unikernel-compiler-wasm && ../../scripts/agent-cargo.sh build --target wasm32-wasip1)
(cd crates/unikernel-vmm && OFFSCRIPT_AGENT_TEST_OPTIMIZED=1 \
  ../../scripts/agent-cargo.sh test --test self_hosted_compiler -- --nocapture --test-threads 1)
```

The tests:

| Test | Checks |
|---|---|
| `kvm_zero_host_call_eval_and_function_constructors` | Exact output, 0 host calls, 1 exit |
| `kvm_zero_host_call_tier0_to_cranelift_tier_up` | Same, with tier-up against Tier-0 only |
| `kvm_compiler_costs_nothing_until_used_and_survives_reset` | Dirty-page A/B, three `reset_to_template` turns, latency |
| `host_wasmtime_runs_seeded_compiler_wasm` | The same `compiler.wasm` on host Wasmtime |
