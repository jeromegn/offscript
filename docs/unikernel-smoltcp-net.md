# Ring-0 networking: virtio-net + smoltcp + rustls (`FLAG_RING0_NET`)

Track BM-3 moves `fetch()` and inbound HTTP serving into the unikernel
itself. With `ControlPage::flags & FLAG_RING0_NET`, the guest drives a PCI
virtio-net NIC from Ring 0 and runs Ethernet, ARP, IPv4, TCP, UDP, DNS,
DHCPv4, TLS 1.2/1.3 and HTTP/1.1 in-guest. A `fetch()` costs no
`HC_YIELD_ASYNC` and no `HC_HOST_CALL` exits, and `serve()` accepts real TCP
connections instead of the `HC_READY_FOR_REQUEST` / `HC_HTTP_RESPONSE`
mailbox. Without the flag nothing changes: no device probe, no allocation,
and `fetch()` keeps the `HC_YIELD_ASYNC` path.

## Layout

| Piece | Where |
| --- | --- |
| NIC driver, TCP/IP, TLS provider, HTTP client/server | `crates/unikernel-net` (`#![no_std]`, own lockfile) |
| Kernel hook (lazy init, fetch backend, serve loop) | `crates/unikernel/src/main.rs`, `mod ring0_net` |
| Fetch routing | `crates/unikernel-host/src/fetch.rs`, `set_ring0_fetch` / `pump_pending_fetches` |
| User-mode device + switch for tests | `crates/unikernel-vmm/src/virtio_net_emu.rs`, `RunRequest::virtio_net` |
| KVM tests | `crates/unikernel-vmm/tests/bare_metal_net.rs` |

### `offscript-unikernel-net`

- **`virtio_net`**: a poll-mode driver for a transitional (`1af4:1000`)
  virtio-net function behind a legacy I/O `BAR0`.
  - It probes with PCI configuration mechanism #1, negotiates only `MAC` and
    `STATUS`, and sets up two split virtqueues: 64 × 2 KiB RX buffers and
    32 × 2 KiB TX buffers.
  - Interrupts are suppressed (`VRING_AVAIL_F_NO_INTERRUPT`). Doorbells are
    batched (at most one `QUEUE_NOTIFY` per queue per stack poll) and skipped
    when the device sets `VRING_USED_F_NO_NOTIFY`.
  - The idle hint is one `ISR` read, which exits to the VMM under a
    hypervisor.
  - Ring and buffer addresses come from `vm_traps::ensure_dma_phys`.
  - Modern-only devices (memory `BAR0`, `1af4:1041`) are not handled yet.
- **`stack`**: a `NetStack<D: NetDevice>` over smoltcp 0.13.
  - Addressing is static (`ControlPage::net_*`, defaulting to QEMU user-net:
    `10.0.2.15/24`, gateway `.2`, DNS `.3`) or DHCPv4 (`net_use_dhcp`).
  - DNS `A` lookups go through a 16-entry / 60 s cache. IPv4 literals skip
    DNS, and `localhost` maps to the gateway.
  - TCP sockets come from a bounded pool: at most 16 sockets, 4 kept idle,
    each with 64 KiB RX and 64 KiB TX buffers allocated on first use.
- **ARP pre-resolution**: smoltcp rate-limits neighbor discovery *globally*
  (one ARP request per second, whatever the address). Talking first to the
  DNS server and then to a second on-link host therefore stalled about
  1 s; the first `fetch()` measured 1004 ms before this fix.
  - `NetStack` now sends its own ARP request for the next hop just before a
    DNS query or TCP connect. smoltcp fills its cache from the reply.
  - Bookkeeping is bounded: 16 entries, re-armed after 50 s.
- **`tls_provider`**: a `no_std` rustls 0.23 `CryptoProvider`.
  - **AEAD**: AES-128/256-GCM via AES-NI in `offscript-unikernel-crypto`
    (TLS 1.3 and TLS 1.2 ECDHE).
  - **Hashing**: SHA-256/384 via SHA-NI/AVX2, with HKDF and the TLS 1.2 PRF
    built on its HMAC.
  - **Key exchange**: `secp256r1` (`p256`).
  - **Signature verification**: ECDSA P-256/P-384 and RSA PKCS#1 / PSS
    (2048–8192-bit) through `rsa`.
  - **Randomness**: the guest CSPRNG ([unikernel-guest-csprng.md](unikernel-guest-csprng.md)).
  - X25519 is not offered: curve25519-dalek picks a SIMD backend on x86_64
    that the soft-float kernel target cannot build.
  - Roots are `webpki-roots` plus any VMM-provisioned anchors.
  - Without AES-NI the TLS client is not created, and HTTPS fails as a
    network error.
- **`http_client`**: HTTP/1.1 with `connection: close`.
  - It decodes `content-length`, chunked and close-delimited bodies, and
    skips 1xx responses.
  - It follows up to 20 redirects, switching POST to GET for 301/302/303.
  - Limits: 64 KiB of headers, 8 MiB of body, 30 s per `fetch()`.
  - URLs are IPv4-only and reject IPv6 literals.
- **`http_server`**: keep-alive HTTP/1.1 with up to 8 connections and 2
  armed listeners.
  - It handles pipelining and half-close (a request followed by FIN is still
    answered).
  - Errors map to 400 / 413 / 431 / 501 / 505.
  - Requests are framed for the JS bridge as `E` + `METHOD\tURL\n` +
    `name\tvalue\n`* + `\n` + body; replies are the bridge's
    `STATUS\n...` egress with exact `content-length` and
    `connection: keep-alive|close`.
- **`ring0`**: `Ring0Net` is the one concrete, non-generic instantiation.
  Everything generic over the device is monomorphized inside this crate, so
  it builds under this crate's profile and its constant data stays out of the
  kernel crate's `.data` (see "Memory" below).

### Kernel hook (`main.rs`)

- `run_guest` installs `ring0_net::fetch` with `set_ring0_fetch`. This is
  only a `fn` pointer in `.bss`.
- The first use under `FLAG_RING0_NET` probes PCI buses 0–7, brings up the
  NIC and builds the stack.
  - It reads the trust anchors the VMM provisions (below), seeds smoltcp
    from the guest CSPRNG (and reseeds it, with fresh ISNs, DNS ids and
    source ports, whenever `resume_generation` or `rng_seed` changes), and
    derives the clock from `rdtsc` / `ControlPage::tsc_khz`.
  - Certificate time is `wall_clock_ns` plus the elapsed TSC.
  - The state is one `Box` behind a `.bss` pointer. A `BUSY` flag rejects
    re-entrant use.
- `pump_pending_fetches` (`fetch.rs`) checks the flag and the installed
  backend.
  - It runs each request to completion in-guest and encodes the response head
    as Offscript's `FetchHead::metadata()` wire format, byte-identical to the
    VMM's `encode_fetch_head_metadata` (`set-cookie` filtered; no body for
    HEAD/204/205/304).
  - It then calls `offscript.fetch.deliver` and drains microtasks on the same
    turn. A network, DNS or TLS error delivers mode 0, so the promise rejects
    with `TypeError`.
- `serve_request_loop` diverts to `ring0_net::serve` when both
  `FLAG_RING0_NET` and `FLAG_REQUEST_LOOP` are set.
  - The loop is: poll → `poll_request` → `RequestDispatcher::handle` (the
    existing `JsRequestBridge` / `offscript.http.dispatch` path) →
    `pump_pending_fetches` → respond.
  - When there is nothing to do, it idles for at most 10 ms.
  - On `FLAG_SHUTDOWN` it flushes queued responses for up to 100 ms and
    returns.
  - Non-UTF-8 request bodies are passed lossily, and a dispatch error
    answers 500.

### Test device + switch (`virtio_net_emu.rs`)

The device needs no root, TAP device or bridge. `RunRequest::virtio_net:
Option<&VirtioNetEmulator>` makes `run_cwasm_once` route `IoIn`/`IoOut` on
`0xCF8..=0xCFF` and `0xC000..=0xC0FF` to the emulator.

- **PCI**: one device at `00:03.0` with a 256-byte I/O `BAR0` at `0xC000`.
  - The legacy virtio register block and both virtqueues are emulated.
  - The Offscript trust-anchor window sits at `BAR0+0xF0`:
    - `0xF0` reads `"OFTA"`;
    - `0xF4` returns the length and rewinds;
    - each `0xF8` read returns the next 4 bytes.
    The blob is a series of `u32 len || DER` records.
  - The driver reads this window only when `BAR0` is at least 256 bytes, so
    it is absent on QEMU.
  - Provisioning needs no ABI change: the VMM is already trusted.
- **Switch**:
  - ARP for all of `10.0.2.0/24`.
  - A DNS responder at `10.0.2.3`: `add_host` names resolve, everything else
    is `NXDOMAIN`.
  - TCP NAT to host sockets. Destinations come from `forward(ip, port, addr)`,
    and any port on the gateway `10.0.2.2` maps to `127.0.0.1`.
  - `listen_inbound(port)` connects loopback clients *into* the guest. The
    SYN is retried while the guest is not listening yet.
  - The link is lossless and in-order, so the TCP endpoint never
    retransmits. It honours the guest's window and MSS, advertises its own
    window from unflushed bytes, and uses no window scaling or SACK.
- **Idle**: an `ISR` read services host sockets and blocks in `poll(2)` for
  at most 1 ms when nothing is pending.
- **Shutdown**: `request_shutdown()` makes the VMM set `FLAG_SHUTDOWN` in
  Slot 2 on the next device exit.
- **Counters**: the device counts PIO exits, frames, and the
  `HC_HOST_CALL` / `HC_YIELD_ASYNC` exits seen while attached.

## Measurements

The host is an AMD Ryzen 9 7950X running Linux 7.3 KVM, shared with other
agents (load about 3). The guest is built with `OFFSCRIPT_AGENT_TEST_OPTIMIZED=1`
(`test262` profile). Results are the median of 4 runs of `tests/bare_metal_net.rs`.
Latencies inside the guest use `performance.now()`. The serve numbers are
round trips measured by a host Rust client.

| Path | Result |
| --- | --- |
| First `fetch("http://api.test.local/items")`, including PCI probe, NIC + stack init, DNS and ARP | 2.5 ms |
| First HTTPS POST, including DNS, TCP and a full TLS 1.3 handshake (P-256 ECDHE, ECDSA P-256 chain) | 1.7–2.8 ms (one 11 ms outlier) |
| Sequential HTTP `fetch()` (new TCP connection each) | **0.19–0.21 ms** |
| Sequential HTTPS `fetch()` (new connection + full TLS 1.3 handshake each) | **1.25–1.28 ms** |
| 4 MiB GET over HTTP | 192–204 MiB/s |
| 4 MiB GET over HTTPS (AES-128-GCM) | 183–186 MiB/s |
| `serve()` keep-alive round trip (`Response.json`) | p50 **85 µs**, p99 129–155 µs |
| `serve()` new connection per request (SYN → response → FIN) | 137–147 µs |
| `HC_HOST_CALL` / `HC_YIELD_ASYNC` exits | **0 / 0** in both tests |
| Whole fetch test (46 TCP connections, 8.8 MB received) | 84 ms `KVM_RUN`, about 1,590 PIO exits |

- **TLS cost**: the TLS-vs-plain gap per connection (about 1.05 ms) is the
  handshake: ECDH, ECDSA verification of the leaf and CA, plus rustls/webpki
  path building.
- **Throughput limit**: 4 MiB transfers are bounded by the emulator's
  per-segment copies and the 64 KiB unscaled window rather than by
  AES-GCM.
- **Exits**: they come from doorbells (one per stack poll that queued
  frames) and `ISR` idle reads. Received frames cost no exit.

## Memory and code size

These figures compare against HEAD `9ac2d57b6`.

- **Guest RX `PT_LOAD`**: 1.88 MiB → 2.55 MiB (+0.67 MiB, of which rustls,
  webpki, RSA and ECC are most). It stays under the 2.8 MiB budget.
  - The new crates build at `opt-level = "s"` (ECC/RSA arithmetic at
    opt-level 2), and the network-only crates turn off the `dev`-inherited
    `overflow-checks` / `debug-assertions`, as release builds do.
  - That saved 66 KiB of RX and 12 KiB of `.data`. Moving the generic instantiation into `Ring0Net` saved another 23 KiB of RX.
- **Guest `.data`**: 113 KiB → 149 KiB (+36 KiB). This is mostly panic
  `Location`s and vtables, which `PIC` places in `.data.rel.ro`, plus GOT
  slots. The new statics all sit in `.bss`: `NET`, `BUSY`, the clocks and
  `RING0_FETCH`.
- **Per network VM (lazy)**:
  - NIC buffers: about 212 KiB (96 × 2 KiB buffers plus two 256-entry legacy rings of about 10 KiB each).
  - TCP: 128 KiB per active socket (at most 16; 4 kept idle for reuse).
  - TLS: rustls record buffers per connection.
  - `fetch()` bodies are bounded at 8 MiB.
  - The fetch test's guest heap high-water mark is 26 MiB; it is dominated by
    two 4 MiB bodies alive as `Vec` + GC array + `ArrayBuffer`.
  - The serve test's is 5.3 MiB.
  - Server buffers shrink back to 16 KiB after large messages.
- **Non-network VMs** get no allocation and no device access. One `fn`
  pointer store goes into an already-touched `.bss` page.

### Known issue: `loop.ts` dirty Slot 3 (604 KiB, limit < 600)

- **Symptom**: `kvm_executes_real_offscript_native_typescript` measures
  600–604 KiB on this branch (596 KiB at HEAD).
- **Diagnosis**: I dumped the KVM dirty bitmap and diffed it against both
  ELFs.
  - Heap and low pages are identical.
  - The difference is 1–2 *read-only* kernel `.data` pages. KVM marks a page
    dirty on the guest's first read of a page the host populated (`rw_init`).
  - The new crates' `.data.rel.ro` and GOT slots are linked between the
    host bridge and wasmtime's hot `.data`. This shifts wasmtime's hot
    entries across one more page boundary.
  - The size and sign of the shift change with unrelated edits: +1/+2/+3 KiB
    of padding gives 604/600/604 KiB.
- **Structural fix** (outside this track's files): in
  `crates/unikernel/linker.ld`, move `*(.data.rel.ro .data.rel.ro.*)` and
  `*(.got .got.*)` from the RW `.data` output section into the RO
  `.rodata` one. They need no runtime relocation in this `-static --no-pie`
  image.
- **Measured with that change**:
  - `.data` shrinks from 149 KiB to 1 KiB;
  - RO grows by 148 KiB, which is shared Slot 0;
  - loop.ts drops from **604 KiB to 532 KiB**;
  - the rest of the `unikernel-vmm` lib suite ran (18 passed, 1 failed).
    I didn't examine that one failure; on this host the THP stage-2 test
    fails at HEAD too.
  It would remove this layout sensitivity for every track.

## Remaining costs and follow-ups

- **Response bodies** are copied TCP → plaintext `Vec` → `Response.body` →
  GC `i8` array. Streaming into the GC array, or delivering chunks, would
  remove one or two copies and the 8 MiB cap.
- **Concurrency**: `fetch()`es run one at a time, blocking within the
  microtask pump. `Promise.all` over N fetches is serialized. A poll-driven
  multi-request client is the next step.
- **Unimplemented**:
  - TLS session resumption: rustls `no_std` disables it by default;
  - the modern virtio-pci transport (`1af4:1041`);
  - IPv6;
  - X25519;
  - HTTP/2.
- **Emulator**: the switch has no DHCP server; tests use the static default
  configuration.
