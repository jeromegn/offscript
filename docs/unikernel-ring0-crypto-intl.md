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
  - SHA-384/512 use unrolled scalar rounds with a rolling 16-word schedule. A
    second copy compiled with `#[target_feature(enable = "bmi1,bmi2")]` (`RORX`
    and `ANDN`) is chosen at runtime.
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

- **Large-buffer compute.** SHA-384/512 and stream gzip/gunzip are still about
  10–20% below the old host round trip on 1 MiB workloads.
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
