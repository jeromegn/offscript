# Unikernel guest CSPRNG

Every random value a guest hands out comes from one cryptographically secure
generator inside the VM (`crates/unikernel-crypto/src/csprng.rs`), seeded from
one place: `ControlPage::rng_seed`, which the host fills with 256 bits from
its operating system's generator on every boot, restore and reset, and which
the guest rereads whenever it or `resume_generation` changes.

## Consumers

| API | Before | Now |
| --- | --- | --- |
| WASI `random_get`, `wasi:random/random` `get-random-bytes` / `get-random-u64` | `xoshiro256**` (state recoverable from 4 outputs, invertible) | guest CSPRNG, written straight into linear memory |
| Web `crypto.getRandomValues` / `randomUUID` | `RDRAND` per call (bulk: `RDRAND`-keyed AES-CTR); host `getrandom` over a VM exit without `RDRAND` | guest CSPRNG |
| Web `crypto.subtle.generateKey` (symmetric) | `RDRAND`; host `getrandom` fallback | guest CSPRNG (key material never leaves the VM) |
| `node:crypto` `randomBytes` / `randomFill` / `randomUUIDv7` | VMM-host `getrandom` over a VM exit | guest CSPRNG, in Ring 0 with no VM exit |
| `node:crypto` `randomUUID` / `randomInt` | a 2048-byte pool on the JS heap, refilled from the VMM host | `randomUUID` is Web Crypto's; `randomInt` fills a 6-byte scratch through Web `getRandomValues`; no pool |
| `node:crypto` key generation, signing salts, OAEP padding, DH keys | VMM-host `getrandom` (the whole operation runs on the host) | unchanged (see "Remaining") |
| `Math.random` | `xoshiro256**` seeded from `rng_seed` XOR its own state, shared with WASI | own `xoshiro256**`, seeded with 256 bits of CSPRNG output at boot and whenever `resume_generation` or `rng_seed` changes; shares no state with anything security-relevant |
| TLS 1.3/1.2 client random, X25519 / P-256 key shares (`unikernel-net`) | `RDRAND` (`RDRAND`-keyed AES-CTR above 512 bytes) | guest CSPRNG |
| TLS session tickets, keep-alive pool | dropped on a `resume_generation` change | also tickets dropped on an `rng_seed` change |
| smoltcp TCP initial sequence numbers, DNS query ids; ephemeral source ports | seeded once from `RDTSC ^ RDRAND` at NIC bring-up; never reseeded after a restore | seeded from the CSPRNG and reseeded (interface rebuilt, new port start) whenever `resume_generation` or `rng_seed` changes |
| `crypto.subtle` key-store token | `rng[0] ^ TSC` | CSPRNG |
| Hash-map seeds | none: guest crates use `BTreeMap`; the JS runtime's tables do not draw randomness | unchanged |

## Construction

ChaCha20 in Bernstein's fast-key-erasure arrangement, using the block function
of `rand_chacha` 0.3.1 (already linked into the guest through `rsa`). One
block-function call under the 256-bit key yields 256 bytes: the first 32
replace the key, the other 224 are handed out once and zeroed as they go.
Requests of 128 bytes or more take a one-time 256-bit key from that buffer
and stream AES-256-CTR under it (the `AES-NI` kernel of `hw_crypto`) straight
into the caller's buffer; without `AES-NI` they stream ChaCha20 instead. The
state never holds a key that produced earlier output, nor output already
handed out, so a later compromise of guest memory does not reveal earlier
values. Known-answer tests: RFC 8439 A.1 for the ChaCha20 block function and
the key erasure, FIPS-197 C.3 for the AES-256 kernel.

`ppv-lite86` runs its portable lanes on this soft-float target (no SSE
in Rust code), about 20 cycles a byte, which is why bulk requests use the
`asm!` AES-NI kernel.

## Seeding

- The kernel calls `csprng::install_seed_source` once at entry with pointers
  to `ControlPage::resume_generation` and `rng_seed`. Every `fill` compares
  both (five volatile reads); when either changed, the key becomes
  `SHA-256("offscript guest csprng reseed v1" || key || rng_seed)` and every
  buffered byte is dropped. The generation is only the "changed" signal: the
  same state and the same seed always continue the same way, so a VM given a
  seed is deterministic (tested), which keeps a deterministic VM possible.
- The seed, not the generation, is what forces a reseed. `resume_generation`
  also tells the guest to drop its NVMe driver, connections and cached host
  state, so some restores keep the snapshot's own generation on purpose:
  `NodeL0::spawn_shell` (the tenant `L1`'s), and a hibernated `L2` resumed
  on its restored NVMe queues. Before this change such a restore ignored its
  seed: every shell spawned from one tenant repeated the template's
  `Math.random`, `random_get` and `node:crypto` pool values.
- The host writes `offscript_unikernel_vmm::fresh_rng_seed()`: 256 bits from
  `getrandom` (the OS generator), on the first boot (`run_cwasm_once`,
  `capture_l0_base`), on every restore, reset and hot swap, and for
  `NodeL0::capture_tenant`. Previously the boot seed was fixed constants XOR
  the wall clock (two boots produced nearly identical bytes), tenant `L1`
  capture used a fixed seed, and restore seeds came from `rand::thread_rng`.
  An all-zero seed passed to a restore or reset is replaced with a fresh one.
- `RDRAND` is read only when `rng_seed` is all zero (bare metal, whose boot
  code itself fills `rng_seed` from `RDSEED`/`RDRAND`, or a host unit test).

## Snapshot boundaries

No random bytes buffered before a snapshot are handed out after it: the
generator drops its buffer on the reseed, `Math.random` restarts from it, and
`node:crypto` no longer keeps a JS-heap pool (`randomUUID` / `randomInt` draw
fresh bytes per call through Web Crypto, from Ring 0). Values a program computed during
`$init` (before the `L1` snapshot) are part of the snapshot and the same in
every instance and after every reset, like any other `$init` state.

## Measurements

Measured on the shared development host (KVM, `test262` profile; other
agents' builds were running, so differences under about 5% are noise).
Before = `21429ddb8`.

WASI `random_get` inside the guest (`kvm_wasi_random_get_throughput_benchmark`,
ns per call):

| Size | Before (`xoshiro256**`) | After |
| --- | --- | --- |
| 16 B | 198 | 217 |
| 32 B | 210 | 278 |
| 64 B | 229 | 400 |
| 256 B | 390 | 542 |
| 4 KiB | 3120 (1.3 GB/s) | 1290 (3.2 GB/s) |
| 64 KiB | 47 500 (1.4 GB/s) | 13 300 (4.9 GB/s) |

Small requests pay for the portable ChaCha20 refill (about 2.6 ns a byte,
every 224 bytes) and a lock; bulk requests stream AES-256-CTR. A vectorized
ChaCha20 block (the kernel builds Rust without SSE, so it would be `asm!`,
like the AES and SHA kernels) is the remaining lever for small requests.

JavaScript, ns per call (`vm_random_api_per_call_cost_benchmark`; `node:crypto`
from `kvm_node_l0_random_values_never_repeat_across_shells_and_resets`):

| Call | Before | After |
| --- | --- | --- |
| `Math.random()` | 104–108 | 106–111 |
| `crypto.randomUUID()` (Web) | 400–420 | 425–437 |
| `crypto.getRandomValues(16 B)` | 297–302 | 317–325 |
| `crypto.getRandomValues(64 KiB)` | 14 000–14 500 | 14 500–15 000 |
| `node:crypto` `randomUUID()` | 1220–1235 | 480–490 |
| `node:crypto` `randomInt(1000)` | 770 | 985–1005 |
| `node:crypto` `randomBytes(16)` | 10 880–11 040 (a VM exit each) | 1725–1760 (0 exits) |

`Math.random` gained a four-word seed comparison per call. `randomInt` pays
for a Web `getRandomValues` call per draw instead of a pool read.

Unchanged within noise (two alternating runs each): the SPSC `Response.json`
burst p50 (7133 / 7484 ns before, 7234 / 7474 ns after), the classic turn
(21–22 µs), `reset_to_template` p50 (8–13 µs per variant), node `L1` shell
hot-swap and reset medians, `examples/loop.ts` dirty RAM (532 KiB both), and
per-turn dirty pages (±1 page by variant). The guest ELF's code grew by
17 KiB (`R E` segment 0x2f55a0 to 0x2f9850 bytes); its writable segment
is the same size (0x12000 bytes).

## Remaining

- `node:crypto` operations other than `randomBytes` and hashing run in the
  VMM process (`HOST_OP_NODE_CRYPTO_CALL`), including key generation, so key
  material and their randomness live on the host. Moving them into the guest
  kernel is a separate change.
- `node:crypto` handles (`KeyObject`, `Hmac`, `Cipher`) are ids into a
  VMM-side table that every reset clears and renumbers from 1, while handles
  created during `$init` stay in the snapshot: after a restore or reset they
  dangle or alias objects the request created.
- A wasm application's own userspace generator (for example Rust's
  `rand::ThreadRng`) seeded before the `L1` snapshot is part of the snapshot;
  only the application can reseed it.
