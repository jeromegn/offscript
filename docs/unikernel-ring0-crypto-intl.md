# Unikernel Ring-0 hardware crypto, in-guest deflate, and Slot 0 Intl canonicalization

Optimization #2 for the Offscript KVM unikernel moves Web Crypto, Web Compression
(`deflate` / `deflate-raw` / `gzip`) and Intl locale canonicalization / fallback
out of `HC_HOST_CALL` RPCs and into Ring 0, so the common paths complete with
**zero VMEXITs**.

## Layout

| Piece | Location | Notes |
| --- | --- | --- |
| Crypto kernels | `crates/unikernel-crypto/src/hw_crypto.rs` | `#![no_std]`, built at opt-level 3 |
| Deflate/gzip codec | `crates/unikernel-crypto/src/deflate.rs` | `miniz_oxide =0.9.1` (same core as the host's `flate2` `rust_backend`) |
| Wasm imports | `crates/unikernel-host/src/crypto_compression.rs` | bridge, built at opt-level `s` |
| Slot 0 locale index | `offscript_intl_host::pack_slot0_locale_index` (`crates/intl-host/lib.rs`) | packed by the VMM |
| Guest lookup | `crates/unikernel-host/src/intl.rs` (`LocaleIndex`, `resolve`) | |
| ABI | `ControlPage::intl_canonical_gpa` / `intl_canonical_len` | page stays 4096 bytes |

`x86_64-unknown-none` is a soft-float target, so the `core::arch` SSE intrinsics
are unusable. Every vector kernel is a self-contained `asm!` / `global_asm!`
block. Feature detection runs `CPUID` once and caches the result in `.bss`. The
cache is dropped whenever `ControlPage::resume_generation` changes, because a
snapshot may be restored on a different host.

### Crypto (all in Ring 0, host fallback only when `CPUID` lacks the instruction)

- **`getRandomValues` / `randomUUID` / `generateKey`**: `RDRAND`, retried 10×.
  An all-ones value is rejected; that is the AMD post-resume erratum signature.
  - Requests of 512 bytes or more use AES-256-CTR (`AES-NI`), keyed by 48 fresh
    `RDRAND` bytes per call. Nothing is retained between calls, and the seed and
    key schedule are zeroized.
- **Digests**:
  - SHA-1 and SHA-256 use `SHA-NI`. These are ports of Linux `sha1_ni_asm.S`
    and `sha256_ni_asm.S`.
  - SHA-384/512 use an AVX2 + BMI2 `global_asm!` kernel when `CPUID` reports
    AVX2 with OS-enabled `YMM` state (see
    [Guest integer codegen, memory primitives and AVX2 SHA-384/512](#guest-integer-codegen-memory-primitives-and-avx2-sha-384512)).
    Otherwise they use unrolled scalar rounds with a rolling 16-word schedule,
    in a copy compiled with `#[target_feature(enable = "bmi1,bmi2")]` (`RORX`
    and `ANDN`) when available.
- **HMAC / HKDF / PBKDF2**:
  - All three use precomputed inner and outer pad states.
  - For SHA-1 and SHA-256, each PBKDF2 iteration is exactly two single-block
    compressions over a prebuilt padded block.
- **AES-GCM / CBC / CTR / KW**:
  - Encryption uses 4-way `AES-NI` kernels, decryption uses `AESIMC`, and GHASH
    uses `PCLMULQDQ`.
  - GCM IVs from 1 to 32 bytes are accepted, which matches the reference CLI.
    The old host RPC accepted only 12- or 16-byte IVs.
- Every secret buffer (key schedules, pads, hash state, keystream) is zeroized
  with volatile writes. MAC verification is constant-time.

### Compression

- `deflate`, `deflate-raw` and `gzip` streams run in Ring 0 while fewer than
  `MAX_GUEST_CODECS = 4` guest codecs are live in a store.
  - Past that cap, and for brotli, they fall back to the host codec, so peak
    guest memory stays bounded.
- The output is byte-identical to the host CLI because both use the same
  `miniz_oxide` version, level 6, and the same post-processing.
- Each step reads linear-memory input in place and writes into a single 64 KiB
  scratch buffer per store. That buffer is kept only while a guest codec is live.

### Slot 0 Intl locale index (`FSIC`)

`UnikernelImage::load_elf_with_capabilities` packs the index automatically
whenever Intl data is present, so callers need no change. The index has three
parts:

- a 32-byte header with magic `FSIC`, version 1, the count of available
  locales, and flags;
- a canonical bitset over the FSI1 available locales;
- per-locale fallback chains for the ICU4X `Language`, `Script` and `Region`
  priorities, plus the unit marker groups.

The guest resolves `canonicalize`, `supportedLocalesOf` and data-key fallback
from these tables. Anything unresolved (unknown markers, rare time zones) still
uses the host.

## Measurements

The host is an AMD Ryzen 9 7950X (`sha_ni`, `aes`, `pclmulqdq`, `rdrand`, no
`sha512` extension). The tests are in `crates/unikernel-vmm/tests/host_capabilities.rs`. "Old"
is the HEAD guest ELF, run back-to-back with the new one.

### ELF (`target/x86_64-unknown-none/test262/offscript-unikernel`)

| | RX `PT_LOAD` | RW filesz | relocations |
| --- | --- | --- | --- |
| HEAD | 0x1f109f (2,035,871 B) | 0x172c0 | 0 |
| this change | 0x1e0d4f (1,969,487 B) | 0x1c7c0 | 0 |

- The RX segment stays inside one 2 MiB hugepage, with 127 KiB of headroom.
- Building the bridge at opt-level `s` saved more space than the crypto and
  `miniz_oxide` code added (~96 KiB).
- The 20 unary Math imports are coerced to `fn(f64) -> f64`, so only one
  `func_wrap` instance is monomorphized.

### VMEXITs and host calls

| Scenario | host_calls before → after | exits before → after |
| --- | --- | --- |
| Web Crypto + Compression round trip (incl. brotli) | 39 → 6 (brotli only) | — |
| Intl suite (FSI1 + rare TZ) | 37 → 5 (rare TZ only) | 38 → 6 |
| L2 durable fetch, final resume | 0 → 0 | — |
| Ring-0 crypto+gzip perf VM | 15,830 → 0 | 15,831 → 1 |
| Ring-0 crypto+gzip parity VM | (fails on HEAD: 1–32 byte GCM IVs) | 1 |
| 7 concurrent streams (codec cap) | 22 (3 streams past the cap use the host) | 23 |

### Throughput: 1 MiB per case in 256 KiB operations, MiB/s

| Operation | old (host RPC) | new (Ring 0) |
| --- | --- | --- |
| SHA-1 | 476–486 | 534–584 |
| SHA-256 | 616–626 | 562–653 |
| SHA-384 / SHA-512 | 407–419 | 333–366 |
| HMAC-SHA-256 | 604–608 | 609–649 |
| AES-256-GCM encrypt / decrypt | 268 / 287–297 | 311–327 / 315–345 |
| AES-128-CTR | 319–322 | 358–382 |
| AES-128-CBC encrypt / decrypt | 297–301 / 370–378 | 277–308 / 345–376 |
| PBKDF2-SHA-256, 100k iterations | 8.5–10.1 ms | 7.6–7.7 ms |
| gzip / gunzip | 53 / 89 | 41–43 / 80–84 |
| `getRandomValues` 64 KiB | 832–844 | 4,024–4,301 |

### Small operations: per-call latency, µs/op

| Operation | old (host RPC) | new (Ring 0) |
| --- | --- | --- |
| SHA-256 digest, 64 B | 7.80 | 1.44–1.54 |
| HMAC-SHA-256 sign, 64 B | 8.59 | 1.90–1.97 |
| AES-256-GCM encrypt, 1 KiB | 13.04 | 3.35–3.52 |
| `getRandomValues`, 16 B | 5.80 | 0.46–0.48 |
| `randomUUID` | 5.35 | 0.48–0.51 |
| gzip stream, 1 KiB | 70.5 | 41–43 |
| SHA-512 digest, 512 KiB (single op) | 784 | 812–834 |
| SHA-256 digest, 512 KiB (single op) | 242 | 226–237 |

### Native kernel throughput

These numbers come from `cargo test --release -- --ignored` in `crates/unikernel-crypto`:

| Kernel | Throughput |
| --- | --- |
| SHA-1 (SHA-NI) | 2.66 GB/s |
| SHA-256 (SHA-NI) | 2.49 GB/s |
| SHA-384/512 (BMI2) | 820 MiB/s |
| SHA-384/512 (AVX2 + BMI2, follow-up below) | 1,070–1,110 MiB/s |
| PBKDF2-SHA-256, 100k iterations | 6.1 ms |
| AES-CTR random fill | 9 GB/s |

## Correctness checks

- `crates/unikernel-crypto` unit tests (`scripts/cargo.sh test --offline --manifest-path
  crates/unikernel-crypto/Cargo.toml`) compare against RustCrypto `sha1` / `sha2` / `hmac` /
  `hkdf` / `pbkdf2` (the crates the reference CLI uses):
  - edge lengths around block boundaries, plus streaming input;
  - the SHA-NI kernels on one million `a` bytes;
  - all PBKDF2 fast paths, including the RFC 6070 vector;
  - bulk and tail random fills.
- `kvm_ring0_web_crypto_and_gzip_zero_vmexit_parity_and_throughput` checks that guest console output is
  byte-identical to the host `offscript` CLI across these cases:
  - all digests and HMAC sign/verify;
  - HKDF and PBKDF2 edge cases and error codes;
  - every AES mode, including tamper detection and padding errors;
  - `deflate`, `deflate-raw` and `gzip` round trips, plus corrupt and truncated
    streams.

## Remaining costs

- **Large-buffer compute.** At the time of this change, SHA-384/512 and
  stream gzip/gunzip were still about 10–20% below the old host round trip on
  1 MiB workloads. The follow-up below reworks SHA-384/512 and re-measures
  both.
  - They are pure scalar code: the same `miniz_oxide` source, with
    byte-identical output.
  - The SHA-384/512 code also runs about 25% slower in the guest than natively
    (before the BMI2 copy was added).
  - Both are consistent with slower guest execution of scalar code, not with
    extra work in this change. Likely causes are 4 KiB EPT mappings and the
    lack of SSE in soft-float codegen; this has not been profiled. The hugepage
    work (Optimization #5) is expected to narrow the gap.
  - For small and medium payloads, the Ring-0 path is 1.7–12× faster.
- **Codec memory.** Each live guest compressor holds about 330 KiB of
  `miniz_oxide` state, and a decompressor about 43 KiB. With at most 4 live per
  store, the bound is about 1.3 MiB plus one 64 KiB scratch buffer.
- **RW `.data`.** The writable segment grew by 21 KiB (`.data` went from
  94,912 to 116,672 B). It is copy-on-write and shared through the L0 snapshot.
- **Still on the host.** Brotli, asymmetric crypto (RSA, ECDSA, Ed25519,
  X25519), and rare time-zone and Intl data keys that are not in the Slot 0
  tables still go through `HC_HOST_CALL`.

## Guest integer codegen, memory primitives and AVX2 SHA-384/512

This follow-up has three parts. It enables integer `x86-64-v3` codegen for the
guest, replaces the freestanding `mem.rs` primitives, and adds an AVX2 + BMI2
SHA-384/512 kernel.

### Why `+sse2` cannot vectorize the guest

- Stable `rustc` bakes `+soft-float` into `x86_64-unknown-none`
  (`rustc_abi = "x86-softfloat"`). LLVM therefore disables the `XMM` and `YMM`
  register classes for all Rust IR, and adding `+sse2` changes nothing.
  - Passing `-soft-float` is deprecated and changes the ABI
    (rust-lang#116344).
- Vector code is only possible in self-contained `asm!` / `global_asm!`
  kernels, which is what `hw_crypto.rs` already does.
- Integer features carry no ABI or interrupt-state impact. They are set in
  `crates/unikernel/.cargo/config.toml`:
  `-C target-feature=+popcnt,+bmi1,+bmi2,+lzcnt,+movbe`.
  - Every guest crate (`wasmtime`, `miniz_oxide`, `dlmalloc`, the crypto
    kernels and the bridge) builds with no new warnings.
  - The ELF gains `movbe` (0 → 147 sites), `shrx`/`shlx`/`sarx` (0 → 355),
    `mulx` (0 → 276), `lzcnt`, `popcnt` and more `andn`/`rorx`.
- **Cargo reads `.cargo/config.toml` from the current directory, not from
  `--manifest-path`.** Build from the crate directory:
  `(cd crates/unikernel && ../../scripts/agent-cargo.sh build --target x86_64-unknown-none)`.
  - From the repository root,
    `./scripts/agent-cargo.sh build --manifest-path crates/unikernel/Cargo.toml --target x86_64-unknown-none`
    builds without these flags and produces 0 `movbe` instructions.
  - Both builds are correct. Only the root-directory build misses the flags.
- The guest now assumes BMI1, BMI2, LZCNT, POPCNT and MOVBE: Intel Haswell or
  AMD Zen and later. The VMM passes the host `CPUID` through and does not
  check these features before boot.

### `mem.rs`

Before this change, `memcpy` ran `rep movsb` for every size, `memset` ran
`rep stosb` for every size, and `memcmp` and `bcmp` compared one byte at a time.
`memmove` with backward overlap used a one-byte volatile loop.

The new primitives use general-purpose registers only. The target is
soft-float, so they never touch `xmm` state and stay safe inside the `#PF` path.

- **`memcpy` / `memmove` up to 64 bytes:** overlapping head and tail
  `u16`/`u32`/`u64` loads, with every load issued before the first store. The
  same code is therefore a correct `memmove` for any overlap.
- **`memcpy` from 65 to 128 bytes:** four 32-byte groups. Larger copies use
  `rep movsb`.
- **`memmove` above 64 bytes:**
  - disjoint ranges use `memcpy`, so `rep movsb` only ever runs on
    non-overlapping ranges;
  - overlapping ranges use 32-byte forward or backward steps.
- **`memset`:** broadcast `u64` head and tail stores up to 128 bytes, then
  `rep stosb`.
- **`memcmp`:**
  - skips equal 32-byte blocks with XOR/OR;
  - compares 8-byte words, swapping byte order only after a mismatch;
  - returns the exact difference of the first differing bytes;
  - uses `lzcnt` to locate that byte.
- **`bcmp`:** 32-byte XOR steps.
  - On this target LLVM's library info has no `bcmp`, so slice `==` lowers to
    `memcmp(..) == 0`. The `memcmp` fast path is the one that matters, and no
    `bcmp` symbol is emitted.
- **No recursion:** loops pass loaded words through an empty `asm!` so that
  loop-idiom recognition cannot turn them back into `memcpy`/`memmove` calls.
  Loop counters use wrapping arithmetic so the dev-derived `test262` profile
  keeps overflow checks out of the loops. The disassembly confirms that none
  of the five functions calls another function.

Native per-call cost (ns, Ryzen 9 7950X with FSRM, same scalar codegen as the
guest; `old` is the previous `mem.rs`):

| n (bytes) | memcpy old → new | memset old → new | memcmp, equal, old → new | memmove, overlapping backward, old → new |
| --- | --- | --- | --- | --- |
| 8 | 2.9 → 1.2–1.4 | 2.2 → 1.0 | 2.1–2.4 → 1.2 | 1.8 → 1.0 |
| 32 | 2.9 → 1.3–1.4 | 2.1 → 1.4 | 7.8 → 1.9 | 5.1 → 4.2 |
| 64 | 2.9 → 1.8 | 2.1–2.3 → 1.9–2.0 | 14.0 → 2.3 | 9.7 → 4.4 |
| 128 | 8.1 → 2.7 | 8.1 → 2.5–2.6 | 26.3 → 3.7 | 19.0 → 4.5–4.8 |
| 258 | 8.9–9.0 → 9.1 | 8.5 → 8.7 | 52–53 → 6.8–7.1 | 38.0 → 6.9–7.0 |
| 4096 | 31.7–31.8 → 31.9–32.0 | 27.0 → 27.2 | 798 → 89 | 602–609 → 81–82 |

On Zen 4, FSRM `rep movsb` costs about 15 cycles below 128 bytes, not the
25–45 cycles sometimes quoted.

One case is slower. A 16-byte `memmove` with a 3-byte backward overlap takes
3.7 ns, against 3.3 ns for the old byte loop. The benchmark repeats
overlapping moves over the same bytes, so the wide reloads likely miss
store-to-load forwarding.

### AVX2 + BMI2 SHA-384/512 (`offscript_sha512_avx2_blocks`)

- **Message schedule:** runs four words at a time in `ymm4..ymm7`.
  - `σ0`/`σ1` use shift pairs, because AVX2 has no 64-bit vector rotate.
  - The two `σ1` halves use lane-isolating `vperm2i128` zeroing, since
    W[t+2] and W[t+3] depend on the W[t] and W[t+1] being computed.
  - One `vpaddq` adds `K512`; the sums go to a 128-byte stack ring.
- **Rounds:** a..h stay in `r8..r15`, renamed through macro arguments.
  - Σ rotations use `RORX` and Ch uses `ANDN`.
  - Maj is computed as `b ^ ((a ^ b) & (b ^ c))`, with `a ^ b` carried into
    the next round.
  - That is about 22 ALU operations per round, close to the 4-ALU throughput
    bound. The vector schedule for the next four words overlaps with the
    rounds that consume the ring.
- **Feature detection:** the kernel is selected only when `CPUID` reports
  `OSXSAVE`, `AVX`, `AVX2`, `BMI1` and `BMI2`, and `XGETBV(0) & 6 == 6`. The
  VMM sets `XCR0 = 7`.
  - `invalidate_features` re-runs detection after a snapshot restore.
  - `sha512_blocks_bmi2` and `sha512_blocks` remain as fallbacks.
- **Interrupt safety:** `isr_common` saves `xmm0..15` with legacy-SSE `movaps`,
  which preserves `ymm[255:128]`, and the `#PF` handler and `mem.rs` are
  integer-only.
- **Exit path:** the kernel zeroes the stack ring and runs `vzeroall`, which
  clears key-dependent message words and avoids AVX-to-SSE transition costs.

Native throughput (`cargo test --release -- --ignored bench_kernels`, 1 MiB × 32):

| SHA-512 path | MiB/s |
| --- | --- |
| AVX2 + BMI2 kernel | 1,065–1,110 |
| scalar `RORX`/`ANDN` copy | 756–783 |
| portable scalar | 729–761 |
| RustCrypto `sha2` 0.10 (reference CLI) | 784–788 |

### Guest measurements

These were measured with `kvm_ring0_web_crypto_and_gzip_zero_vmexit_parity_and_throughput`
(Part A, a fresh VM per run). The host was busy, with a load average of about 9
from other agents' builds, so the table gives medians. The ELFs were run in
alternation.

- **HEAD:** commit `6bf98eb70`, 6 runs.
- **no flags:** the new `mem.rs` and AVX2 kernel, built from the repository
  root without the target features. 3 runs.
- **this change:** the new code built from `crates/unikernel`. 6 runs.
- **host CLI:** the reference `offscript` binary, 15 runs.

All runs kept parity: 0 host calls and 1 exit.

| Operation | HEAD | no flags | this change | host CLI |
| --- | --- | --- | --- | --- |
| SHA-384, 1 MiB in 256 KiB ops, MiB/s | 354 (308–371) | 432 | 442 (405–465) | 601 |
| SHA-512, 1 MiB in 256 KiB ops, MiB/s | 359 (285–374) | 441 | 437 (408–457) | 606 |
| SHA-512 digest of 512 KiB, µs/op | 837 (799–996) | 572 | 567 (542–740) | 831 |
| gzip, MiB/s | 41.2 (36.8–42.9) | 40.5 | 40.7 (37.6–42.5) | 53.8 |
| gunzip, MiB/s | 80.2 (62.7–83.5) | 78.5 | 80.5 (73.8–84.3) | 118 |
| gzip 1 KiB stream, µs/op | 43.3 | 43.7 | 43.3 | 33.8 |
| SHA-256, 1 MiB, MiB/s (unchanged path) | 638 | 620 | 616 | 1,263 |

- **SHA-384/512:** about 23% faster on the 1 MiB case. A single 512 KiB
  digest is 32% faster, and now beats the host CLI (567 µs against 831 µs).
- **gzip and gunzip: no measurable change.** The `mem.rs` speedups are real
  per call, but `miniz_oxide` is not bound by them.
  - The compressor matches with its own `u64` reads and writes LZ codes
    inline.
  - The decompressor copies short matches inline.
  - The integer target features also show no gain within this noise:
    compare the "no flags" and "this change" columns.
- **Remaining gap on the 1 MiB rows.** Every digest has it, including SHA-256,
  whose single 512 KiB op is already faster than the host's (222–255 µs
  against 367–494 µs). This points at per-operation work outside the kernels:
  the JS/Wasm side's handling of each 256 KiB input and fresh Slot 3 pages.
  - This is an inference and has not been profiled.
  - A warm-up pass to separate first-touch faults did not fit: the extra
    garbage exhausts the 24 MiB Slot 3 on HEAD and on this change alike.

### ELF

| | `.text` | RX `PT_LOAD` | RW filesz | relocations |
| --- | --- | --- | --- | --- |
| HEAD `6bf98eb70` | 0x1b7763 (1,800,035 B) | 0x1e1d7f (1,973,631 B) | 0x1c878 | 0 |
| this change, root build (no flags) | 0x1b4ee3 (1,789,667 B) | 0x1decff (1,961,215 B) | 0x1c848 | 0 |
| this change, `crates/unikernel` build | 0x1b43f3 (1,786,867 B) | 0x1decff (1,961,215 B) | 0x1c848 | 0 |

- `.text` shrinks by 13 KiB. `.rodata` starts on a 4 KiB boundary, so both new
  builds end the RX segment on the same page, 133 KiB below 2 MiB.
- The SHA-512 kernel adds 4,160 B.
- The net shrink is in string-matching code: `wasmtime`
  `Metadata::check_compatible` (−6.6 KiB) and the `target_lexicon` `FromStr`
  impls (about −6 KiB).
  - Under LTO, the old 9-instruction byte-loop `memcmp` was likely inlined and
    unrolled at those call sites. The new, larger `memcmp` stays a call.

### Checks

- **`mem.rs` differential test** against reference semantics. A host copy with
  renamed symbols checks 3.9 million cases at `-O` with debug assertions and
  overflow checks, and again at `-O0`:
  - every `n` from 0 to 300;
  - source and destination alignments 0–8;
  - every overlap distance for `memmove`, in both directions;
  - every single-byte difference position and sign for `memcmp` and `bcmp`,
    with a later byte perturbed.
- **`crates/unikernel-crypto` tests:**
  - every SHA-384/512 path (AVX2, BMI2, portable) against RustCrypto `sha2`,
    for 0, 1, 111, 112, 127, 128, 129, 239, 240, 255, 256, 257, 1000, 4096,
    4097 and 65,613 bytes, at alignment offsets 0, 1 and 7;
  - raw compressions from random chaining values over 1–9 blocks;
  - the existing digest, HMAC, HKDF, PBKDF2 and SHA-NI tests.
- **`agent-cargo.sh` cannot run the crypto tests.** It forces
  `--features test262-cache`, which this crate does not define. They run with
  `scripts/cargo.sh test --offline --manifest-path crates/unikernel-crypto/Cargo.toml --lib`.
- **Guest parity:** the Ring-0 parity workload stays byte-identical to the
  reference CLI.
