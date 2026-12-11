# Unikernel networking: connection reuse, Ring-0 sockets, virtio-net 1.0, VMM backends

Track DW-4 builds on the Ring-0 smoltcp/rustls stack (`crates/unikernel-net`,
BM-3) in four areas:

1. `fetch()` keeps HTTP/1.1 and HTTPS connections alive and resumes TLS
   sessions. It also gains a `no_std` X25519 key exchange.
2. `node:net` / `node:tls` sockets, including STARTTLS, run entirely in Ring 0
   and never use `HC_HOST_CALL` or `HC_YIELD_ASYNC`.
3. A modern virtio-net 1.0 driver (PCI vendor capabilities, MMIO,
   `VIRTIO_F_VERSION_1`) sits next to the legacy port-I/O driver. The VMM
   emulates both transports.
4. The VMM gets a pluggable `NetBackend`, the default user-mode switch, packet
   capture, and an `EgressPolicy` against SSRF.

## `fetch()`: keep-alive pool, retry, TLS resumption

* `ConnPool` (`http_client.rs`) holds at most **4** idle connections, keyed
  by `(scheme, host, port)`. Each one stays at most **15 s**. Before reuse,
  a connection is checked: it must still be established, must have no
  unsolicited bytes, and (for TLS) must not have received `close_notify`.
* These connections are never pooled:
  * responses with `connection: close`, on either the request or the
    response;
  * HTTP/1.0 responses;
  * bodies without a clear end (read until EOF), or with extra bytes after
    the body.
* A request that fails on a *reused* connection is retried once on a fresh
  connection. This happens only if the server could not have acted on it:
  either nothing of the request was written, or the method is idempotent.
  The retry is counted in `PoolStats::retried`.
* `SessionCache` (`tls_provider.rs`) keeps TLS 1.3 tickets and TLS 1.2
  sessions for **16** server names, with **4** tickets each, evicting FIFO.
  `Ring0Net::reset_connections` clears it, together with the pool and every
  socket. This runs when the VM resumes from a snapshot (a new
  `resume_generation`), so restored VMs never share tickets or peers.
* X25519 (`x25519.rs`, RFC 7748, 5×51-bit limbs) is the preferred key
  exchange, ahead of secp256r1. The RFC 7748 test vectors pass, as do TLS 1.2
  and 1.3 handshakes against an X25519-only rustls server.

Measured with 20 sequential HTTPS `fetch()`es inside KVM, plus one warm-up
request per origin (`tests/net_backend_and_sockets.rs`,
`kvm_fetch_keep_alive_and_tls_resumption_over_20_sequential_requests`). Each
figure is the mean over 20 requests; the ranges cover two quiet runs.

| Mode | ms / request | Server-side count |
|---|---|---|
| Full handshake per request (the old behaviour) | **1.05 – 1.16** | 21 connections, 21 full handshakes |
| `connection: close`, resumed handshake | **0.45 – 0.52** | 21 connections, 20 resumed |
| Keep-alive (pooled) | **0.079 – 0.090** | 1 connection, 21 requests |
| HTTP, `connection: close` | 0.24 – 0.27 | 21 connections |
| HTTP, keep-alive | 0.11 | 1 connection |

So sequential HTTPS to one origin drops from about 1.1 ms to about 0.08 ms
per request, about 13× faster. When the server closes every connection,
resumption still halves the cost. Every run makes 0 `HC_HOST_CALL` and 0
`HC_YIELD_ASYNC` exits. BM-3's serve benchmark is unchanged (keep-alive p50
84 µs).

## Ring-0 `node:net` / `node:tls`

`unikernel-net/src/sockets.rs` defines `SocketTable`, a non-blocking
socket state machine:

* Socket states: `Connecting → [Handshaking] → Open → Lingering`.
* Events: `Connected`, `TlsUpgraded`, `Data`, `Eof`, `Error`. They map to
  `EV_CONNECTED=1 … EV_RETIRED=6`, the same codes `node_compat/io_host.rs`
  and `mod_net.js` use.

Limits:

| Limit | Value |
|---|---|
| Sockets | 8 |
| Queued writes per socket | 8 MiB (writes beyond this fail with `EPIPE`) |
| Data delivered per poll per socket | 256 KiB |
| Linger for graceful closes | 2 s |

Behaviour:

* Plain sockets write straight into the smoltcp buffer, so there is no
  intermediate copy.
* For STARTTLS (`tls.connect({ socket })` → `TCP_OP_UPGRADE_TLS`),
  plaintext queued before the upgrade is sent first, and writes made after
  it are encrypted.
* `destroy` with unread data, or while still connecting, sends `RST`.
  Otherwise the socket lingers until `close_notify` and `FIN` go out.
* TLS errors carry Node's codes: `ERR_TLS_CERT_ALTNAME_INVALID`,
  `CERT_HAS_EXPIRED`, `UNABLE_TO_VERIFY_LEAF_SIGNATURE`,
  `ERR_SSL_HANDSHAKE_FAILURE`, `ECONNREFUSED`, `ETIMEDOUT`, `ECONNRESET`.

Host bridge (`unikernel-host/src/net_sockets.rs`):

* `node_tcp_start` / `node_tcp_ctl` go to the kernel's `Ring0SocketOps` when
  `FLAG_RING0_NET` is set.
* The registered socket poller does the following:
  1. polls the stack, idling the NIC while nothing is ready;
  2. delivers events through `offscript.node.tcp_deliver`;
  3. runs `func/fs_promise_drain`, which drains microtasks and
    `process.nextTick`s.
* After `wasi:cli/run` returns, `main.rs` pumps this until no socket is left.
* After a snapshot resume, every open socket gets `ECONNRESET`, because its
  peer belongs to the VM that took the snapshot.

Whole-program `--node-compat` builds strip `func/*` exports. Without a drain
export, any socket callback that schedules a `nextTick` stalls, for example a
`TLSSocket` created inside a `data` handler. `node_compat::configure`
therefore also exports `func/fs_promise_drain` whenever it exports
`offscript.node.tcp_deliver`. Builds without `--node-compat` do not change.

Measured (`kvm_node_net_postgres_starttls_and_direct_tls_in_ring0`): a
PostgreSQL v3 session runs over the legacy or modern transport, with
0 `HC_HOST_CALL` and 0 `HC_YIELD_ASYNC` exits. The session goes:
`SSLRequest` → `S` → `tls.connect({ socket })` → startup → `AuthenticationOk`
→ 2 queries → `Terminate`. After it, the test makes two direct `tls.connect`
echo connections and gets `ECONNREFUSED` from a closed port.

* Whole run: 59 ms `kvm_run`, about 250 exits, 6.0 MiB GC heap high-water
  mark, 4.6 MiB dirty Slot 3.
* First PostgreSQL session: about 45 ms. This includes first use of the NIC,
  ARP, DNS, the TLS provider, and the `net`/`tls` modules. I have not broken
  it down further.
* Direct TLS echo: 2.4 ms with a full handshake, 1.6 ms resumed.

## virtio-net 1.0 (modern) driver and device

Driver (`unikernel-net/src/virtio_net.rs`):

* `probe` accepts `1af4:1041` (modern) and `1af4:1000` (transitional or
  legacy). `VirtioNet::new` picks the modern transport when the device
  exposes the vendor capabilities and `VIRTIO_F_VERSION_1`. Otherwise it
  falls back to the legacy I/O BAR.
* The modern capabilities are common, notify, ISR and device config
  (cap id `0x09`).
* The modern path negotiates `VERSION_1` + `FEATURES_OK`. It writes 64-bit
  queue addresses as 32-bit halves, uses 64-entry queues and the 12-byte
  header (`num_buffers = 1`), and notifies at
  `notify_off × notify_off_multiplier`.
* A BAR the firmware left unprogrammed is assigned. The kernel maps MMIO
  uncached (`vm_traps::map_mmio_uc`). `ControlPage::virtio_net_mmio_gpa`
  can override the address.

Device (`unikernel-vmm/src/virtio_net_emu.rs`):

* `Transport::{Legacy, Modern, Transitional}`. The modern BAR4 is 16 KiB at
  `0xFE01_0000`: common config at 0, ISR at `0x1000`, device config at
  `0x2000`, notify at `0x3000` with a multiplier of 4.
* `VcpuExit::MmioRead/MmioWrite` inside that window are routed to the
  emulator, ahead of the NVMe fallback.
* Over the modern transport, the test trust-anchor window is read from
  device config `+0xF0`.

Measured (`kvm_modern_legacy_and_transitional_virtio_net_transports`): each
transport runs two HTTP fetches, one HTTPS fetch and a 384 KiB HTTPS body
(checked byte for byte), plus the `node:net` PostgreSQL app on the modern
transport.

| Transport | Exits | `kvm_run` |
|---|---|---|
| Legacy | 231 port-I/O exits | 51 ms |
| Modern | 58 port-I/O (PCI config only) + 233 MMIO exits | 53 ms |

QEMU's own `virtio-net-pci` also works, in both `disable-legacy=on` and
`disable-modern=on` modes. It boots via PVH with user networking, fetches over
keep-alive and exits through `isa-debug-exit`; each boot takes 116 – 136 ms
(`qemu_virtio_net_pci_modern_only_and_legacy_only_fetch`).

## VMM `NetBackend`, user switch, capture, egress policy

`unikernel-vmm/src/net_backend.rs`:

* **`trait NetBackend: Send`** has these methods:
  * `poll_tx_frame(&[u8])` and `poll_rx_frame() -> Option<Vec<u8>>`, for
    Ethernet II frames;
  * `poll_idle(timeout) -> bool`;
  * `quiesce_for_snapshot()` and `reset_connections()`, which return the
    number of host sockets closed;
  * `stats()`;
  * `user_switch()`, which gives access to `add_host` / `forward` /
    `listen_inbound`.

  Use `VirtioNetEmulator::with_backend(transport, Box<dyn NetBackend>)` to
  plug one in; the test suite defines its own counting backend this way.
* **`UserSwitchBackend`** is the default. It provides ARP, DNS (names you
  register, and optionally upstream resolution) and a TCP relay to host
  sockets. The relay follows the guest's window and MSS and closes with
  FIN/RST. Port forwards and inbound listeners are supported, and
  `10.0.2.2` maps to host loopback.
* **`PacketCaptureBackend<B>`** wraps any backend. It logs
  `(Direction, frame)` pairs into a bounded `VecDeque`, dropping the oldest
  beyond `cap`.
* **`EgressPolicy`** has these constructors:
  * `allow_all_for_tests()`, which `VirtioNetEmulator::new()` uses;
  * `public_internet_only()`, which blocks `0/8`, `10/8`, `100.64/10`,
    `127/8`, `169.254/16`, `172.16/12`, `192.0.0/24`, `192.168/16`,
    `198.18/15`, `224/4` and `240/4`;
  * explicit exceptions with `allow_cidr`, `allow_host_port`, and
    `allow_dns_name` (exact names or `*.suffix`).

  Lookups for denied names get `NXDOMAIN`. A denied SYN gets `RST`, so
  `fetch()` rejects with a `TypeError` and `net.connect` fails with
  `ECONNREFUSED`. An address that an allowed name resolved to may be
  connected. The policy checks both the guest-visible address and the real
  host address, so `10.0.2.2` cannot be used to reach host loopback. Counters:
  `dns_denied`, `tcp_denied`, `host_sockets`, `sockets_reset`.

Measured (`kvm_egress_policy_blocks_ssrf_allows_named_service_and_resets_host_sockets`):

* Blocked: `169.254.169.254`, `metadata.google.internal` (`NXDOMAIN`),
  `localhost:<port>`, `10.0.2.2:<port>`, `10.20.30.40` and `192.168.1.1`.
  Each rejects with a `TypeError`, and the loopback server sees 0
  connections. The `dns_denied` counter is 1 and `tcp_denied` is 5.
* Allowed: `db.internal:5432` serves 3 requests over one keep-alive
  connection.
* The capture contains the ARP, the denied SYN, and the `RST` that answers
  it.
* `reset_connections()` closes the one remaining host socket, so 100% are
  cleaned (`host_sockets` 1 → 0), and the server sees the close.

## Memory and code size

* Guest ELF: the RX `PT_LOAD` is **2.90 MiB** (was 2.83 MiB, +72 KiB; budget
  ≤ 3.2 MiB). The RW `PT_LOAD` is 0.07 MiB, and there are no relocation
  sections.
* `examples/loop.ts` dirty Slot 3 is **532 KiB**, under the 600 KiB limit
  (`kvm_executes_real_offscript_native_typescript`).
* Fixed per-VM retention once networking is in use:
  * the pool: at most 4 idle connections, each holding smoltcp buffers and
    a TLS state;
  * the session cache: at most 64 tickets of a few hundred bytes each;
  * the socket table: at most 8 slots.
* Large buffers are released after use:
  * a socket's write queue (capped at 8 MiB) after it drains;
  * TLS plaintext buffers beyond `PLAIN_RETAIN`;
  * the event scratch vector beyond 256 entries;
  * the relay's per-connection `to_host` buffer beyond one window.
* Remaining costs:
  * each `Data` event is copied once from the TLS/smoltcp buffer into a
    `Vec`, and once more into the guest `Uint8Array`;
  * the user switch's relay doesn't retransmit. That is safe because the
    virtual wire is lossless, but a custom lossy backend would need its own
    retransmission.

## Tests

* `crates/unikernel-net`: 22 unit tests, run with `scripts/cargo.sh test
  --offline --manifest-path crates/unikernel-net/Cargo.toml`. They cover:
  * pool reuse and retry;
  * TLS 1.2 and 1.3 resumption;
  * an X25519-only server;
  * the raw, TLS and STARTTLS socket state machine, including the first
    encrypted write arriving after `TlsUpgraded`.
* `crates/unikernel-vmm`:
  * `--lib`: `net_backend::*` and `virtio_net_emu::*`;
  * `--test bare_metal_net`;
  * `--test net_backend_and_sockets`, all of the KVM and QEMU cases above.
    The QEMU case is skipped when `qemu-system-x86_64` is not available.
