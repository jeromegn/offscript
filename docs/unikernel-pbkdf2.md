# PBKDF2 for standalone Wasm

Vaultwarden on `unikernel/wasm` at `51dd06c` uses RustCrypto for password
hashing. Its Wasm file includes the portable implementation. When packaging
with this version of Offscript, the guest kernel runs the common 32-byte
PBKDF2-HMAC-SHA256 operation. Deploy the package with a kernel built from
the same checkout. Older packages continue to use their original code.
The port still has unrelated uses of ring.

## Opting in

A module defines and exports a function named
`offscript_crypto_v1.ocv1_pbkdf2_sha256` with seven i32 parameters and one
i32 result. On a runtime without the optimization, the function returns
-1 to request the app's fallback. The Vaultwarden marker is a two-instruction
Wasm stub assembled separately so Rust LTO cannot fold away the call.

The [packager](../src/unikernel_package_pbkdf2.rs) checks the marker's type,
appends the import `offscript_crypto_v1` / `ocv1_pbkdf2_sha256`, shifts
function references and replaces the marker body with a forwarding call.
Only opted-in standalone modules require this pass. The pass-through
runtime re-exports the import to the unit. No HTTP changes or requests
to the VMM are involved in the derivation.

| Argument | Meaning |
|---|---|
| mode | 0 to derive, 1 to verify |
| password, password_len | Unsigned byte offset and length in the caller's exported memory |
| salt, salt_len | Unsigned byte offset and length |
| rounds | 1 through 1,000,000 |
| key | Unsigned offset of the 32-byte output or expected value |

Each input is limited to 4096 bytes. Status 0 means success, 1 unknown
operation, 2 invalid memory, 3 unsupported length or cost, and 9 mismatch.
The app falls back to the portable path on -1 or 3, preserving the full
iteration count. A mismatch never triggers a second derivation.

The [guest implementation](../crates/unikernel-crypto/src/password.rs)
borrows the input slices, checks all ranges up front and derives one block
into a zeroizing stack buffer. Derivation writes the output last, so the
input and output can overlap. Verification uses `subtle` to compare fixed
lengths and returns only the status. The import keeps no key cache. It
occupies a vCPU worker until the operation finishes.

## Hardware dispatch in the VM

The guest **is the kernel**. It boots directly on a KVM virtual CPU, uses
`#![no_std]` and targets [`x86_64-unknown-none`](https://doc.rust-lang.org/rustc/platform-support/x86_64-unknown-none.html).
That target defaults to avoiding vector registers. The VMM enables XMM
state, but RustCrypto's `cpufeatures` 0.2.17 skips detection on
`target_os = "none"`. Enabling detection alone produced an LLVM lowering
error on the guest's soft-float target with Rust 1.99.

The guest's [CPUID cache](../crates/unikernel-crypto/src/hw_crypto.rs)
already checks SHA, SSSE3 and SSE4.1. The import checks for a change in
resume generation or VM seed before using that cache. The
[digest adapter](../crates/unikernel-crypto/src/password/sha256.rs)
selects the backend when RustCrypto prepares the HMAC states. Copies of
those states carry the selection through the rounds. There is no CPU
probe per block, additional heap allocation or VM service for hashing.
Both paths use RustCrypto PBKDF2 and HMAC. Without the required features
the adapter calls `sha2::compress256`, which is scalar on this target.

For the fast path the [build script](../crates/unikernel-crypto/build.rs)
compiles just the RustCrypto SHA-NI compression routine as a separate
`no_std` archive using the `x86_64-unknown-linux-gnu` Rust target, which
must be installed on the build machine. This gives LLVM an XMM-capable
code generation target. It disables the red zone, uses only pointer and
integer arguments and links the code statically into the guest. The
object has no undefined symbols. The Linux host never receives a request
to derive a password. The intrinsic implementation and round constants
are copied from `sha2` 0.11.3 under its
[MIT license](../crates/unikernel-crypto/sha-ni/LICENSE-MIT). Review those
files separately when upgrading the dependency.

## SHA-NI measurements on 12 December 2026

Same guest kernel, Vaultwarden package, and copies of one existing local
WAL volume. The second VMM build temporarily cleared just the SHA bit
in virtual CPUID leaf 7. Two runs of ten loopback password grants per
configuration, in opposite orders, with 600,000 iterations. The server
ran on CPUs 10–13 and the client on 14–15 on a shared host.

| Virtual CPU | Minimum | Median | Maximum |
|---|---:|---:|---:|
| SHA exposed | 77.7 ms | 86.8 ms | 97.3 ms |
| SHA masked | 211.8 ms | 220.6 ms | 231.3 ms |

The guest ELF gained 1,608 bytes of text and 592 bytes of data over the
scalar build according to `size`. After linker alignment the executable
load segment grew by 668 bytes. The writable segment and mapped page
counts stayed the same. The import ABI and package are unchanged.
The test used separate boots. Moving a live VM across different CPUs
during an instruction sequence was outside the test.

## Initial comparison on 12 December 2026

Each row includes two runs of eight password grants against a copy of
the same Vaultwarden volume. The first pass ran guest, portable, original.
The second ran in reverse. The Python client timed the loopback password
grant separately from prelogin and client key derivation. The server kept
600,000 iterations. The machine was shared with other builds.

| Implementation | Minimum | Median | Maximum |
|---|---:|---:|---:|
| Original Wasm package | 470 ms | 479 ms | 505 ms |
| RustCrypto in Wasm | 247 ms | 254 ms | 279 ms |
| RustCrypto in the guest kernel, scalar | 213 ms | 217 ms | 245 ms |

The portable and guest packages came from the same Wasm file using the
previous and updated packagers respectively. The Wasm file grew by 3,937
bytes. The guest ELF gained 9,536 bytes of text and 272 bytes of data.
The linked package was 11 bytes larger than the portable one. The marked
module took about 220 ms to prepare before the roughly 4.6 s AOT compile.

The KVM test in `src/unikernel_package.rs` covers empty and maximum inputs,
long passwords, two-block SHA padding, mismatch, invalid ranges, bounds,
overlapping buffers and an import-free module. Vaultwarden E2E covered
both directions of old/new hash compatibility, wrong-password rejection,
registration, restart, cipher decryption and an encrypted attachment. See [the deployment steps](unikernel-vaultwarden.md).
