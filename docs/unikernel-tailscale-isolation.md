# Tailscale listener isolation for multi-tenant unikernel hosts

Track TS-3 asks whether Tailscale can isolate the listener of each Offscript
app without one `tailscaled` per app. Example: Vaultwarden next to other
self-hosted apps, each with its own tailnet name, certificate, and access rule.

**Answer:** use one host `tailscaled`, publish each app as a Tailscale Service
(`svc:<app>`), and back each Service with a per-app Unix domain socket.
Offscript opens no TCP port at all. `src/unikernel_tailscale.rs` implements
the Offscript side: per-app sockets, identity checks, and pre-wake access
control. Per app it costs about **1.4 KiB of RSS and one file descriptor**
(measured below), compared with about **26 MiB of private memory and 33
threads** for each extra `tailscaled`.

## Goals and threat model

An app is isolated when all of the following hold:

1. **No public or loopback listener.** Nothing on `0.0.0.0` or `127.0.0.1`.
   Another local user or a compromised neighbouring app cannot connect to
   the app or forge requests to it.
2. **Per-app tailnet identity.** Each app has its own MagicDNS name, TLS
   certificate, and policy target. For example,
   `https://vaultwarden.<tailnet>.ts.net` is open only to `tag:personal`,
   while `https://share.<tailnet>.ts.net` has a different rule.
3. **No cross-tenant routing.** A request for one app cannot reach another,
   whatever its `Host:` header says.
4. **Caller identity the app can trust.** Identity headers are either set by
   `tailscaled` or verified through it, and never copied from the client.
5. **Unauthorized callers never wake a VM.** Policy is checked before
   dispatch, so a disallowed peer cannot trigger an `L1`/`L2` restore.
6. **Cost proportional to the unikernel.** A tenant VM is a few KiB of dirty
   state, so the per-app cost of the network front end must be of the same
   order, not tens of MiB.

Root on the host and the `tailscaled` process are trusted. Each one can
already read every VM's memory or impersonate the node.

## What this host runs (measured 2026-12-11)

| Item | Value |
| --- | --- |
| `tailscale version` | 1.104.5 (go1.27.4) |
| `tailscale serve` targets | port, `host:port`, `http(s)://`, `https+insecure://`, **`unix:/path.sock`** (help text: "Linux/macOS/BSD only") |
| Services CLI | `serve --service=svc:<name>`, `serve advertise`, `serve drain`, `serve clear`, `serve get-config`/`set-config` |
| Other serve flags | `--accept-app-caps`, `--proxy-protocol`, `--tls-terminated-tcp`, `--tun` (Services only) |
| `tailscaled` process | runs as root; LocalAPI at `/run/tailscale/tailscaled.sock` (mode `0666`) |
| `tailscaled` memory, 9 peers, idle | **VmRSS 51.7 MiB** = 25.7 MiB anonymous + 25.9 MiB file-backed; VmHWM 63.0 MiB; **33 threads** |

The file-backed half is the binary's text, which page-cache sharing would
split between several `tailscaled` processes. The anonymous half would not be
shared, so each extra `tailscaled` costs at least **≈26 MiB**, plus about 30
threads, its own WireGuard UDP sockets, a control long-poll, a DERP
connection, and a device slot in the tailnet.

The `.tailscaled-wrapped` binary contains the strings `X-Forwarded-For`,
`X-Forwarded-Host`, `Tailscale-Headers-Info`, `tailscale.com/s/serve-headers`,
`Tailscale-User-Login`, `Tailscale-User-Profile-Pic`,
`local-tailscaled.sock` (the LocalAPI host name), and `no match for IP:port`
(the WhoIs 404 message). That matches the behaviour assumed below. A string in
a binary does not prove which code path sets it: the deployment checklist
includes a check that serve forwards `X-Forwarded-For` to Unix-socket
backends.

## Architecture A (recommended): one `tailscaled` + Tailscale Services + per-app Unix sockets

```
tailnet peer ──WireGuard──▶ host tailscaled ──TLS terminate (cert for vaultwarden.<tailnet>.ts.net)
                               │ policy: grant src=tag:personal dst=svc:vaultwarden ip=443
                               ▼
                 unix:/run/offscript/apps/vaultwarden.sock   (0600, peer uid checked)
                               ▼
        offscript: strip/verify identity ─▶ app ACL ─▶ wake & dispatch to the vaultwarden VM
```

### Tailscale Services (`svc:<app>`)

From [KB 1552](https://tailscale.com/kb/1552/tailscale-services) and
[KB 1589](https://tailscale.com/kb/1589/tailscale-services-configuration-file):

* Each Service has its own **MagicDNS name and TailVIP**
  (`<name>.<tailnet>.ts.net`). With an HTTPS endpoint, Tailscale provisions a
  **TLS certificate** for that name. Several Services on one host therefore
  get distinct names and certificates, and all of them can use port 443.
* A Service is a first-class **policy destination**:
  `{"src": ["tag:personal"], "dst": ["svc:vaultwarden"], "ip": ["443"]}`.
  The packet filter drops disallowed peers before any byte reaches the host.
  A TailVIP only accepts incoming connections, and only on its configured
  ports.
* Hosts are approved by an admin, or automatically through
  `"autoApprovers": {"services": {"svc:vaultwarden": ["tag:offscript-host"]}}`.
* **Requirements:** a Service host must have a **tag-based identity**
  ("you cannot use a device authenticated with a user account as a Service
  host"). Hosts need Tailscale v1.86 or later. Clients need v1.94, or Linux
  clients on 1.93 or earlier need `--accept-routes`. A Service is defined in
  the admin console or through the API before its host is approved.
* Setup is one command per app, run as root (serving a Unix socket needs
  root):
  `tailscale serve --service=svc:vaultwarden --https=443 unix:/run/offscript/apps/vaultwarden.sock`.
  The `set-config` file format (version `"0.0.1"`, `"tcp:443"` endpoint
  keys) documents only `http://`, `https://` and `tcp://` host:port targets.
  The Unix-socket mapping is therefore made with the CLI and can be captured
  with `tailscale serve get-config --all`.

### `tailscale serve` without Services

On a tailnet without Services, plain `tailscale serve` still works, but all
apps share the **node's single name and certificate** and are separated by
HTTPS port:
`tailscale serve --bg --https=8443 unix:/run/offscript/apps/share.sock`.

| | `serve` (one node) | Services (`svc:<app>`) |
| --- | --- | --- |
| Name / certificate | one per node, apps on different ports or paths | **one per app** |
| Policy target | `tag:host` + port, so per-app rules are per-port | **`svc:<app>`** |
| Host identity | user-owned or tagged node | must be tagged |
| Moving an app to another host | clients must change name | re-advertise; name stays |
| Path mounts (`--set-path`) | the app must tolerate a path prefix | not needed |

Both modes use the same Offscript code. `generate_tailscale_service_config`
emits both command sets.

### Caller identity

According to [KB 1312](https://tailscale.com/kb/1312/serve), serve's HTTP
proxy:

* sets `Tailscale-User-Login`, `Tailscale-User-Name`, and
  `Tailscale-User-Profile-Pic`, plus `Tailscale-App-Capabilities` with
  `--accept-app-caps` (v1.92+). Non-ASCII values use RFC 2047 Q encoding,
  for example `=?utf-8?q?Ferris_B=C3=BCller?=`;
* **removes client-supplied copies** of these headers;
* sets **no user headers for traffic from tagged devices**, and none for
  Funnel traffic.

The last point matters for the example policy. A phone tagged
`tag:personal` arrives with no user headers, so tag-based rules need the
second source: `tailscaled`'s LocalAPI
`GET /localapi/v0/whois?addr=<ip>`. That call returns the node (name,
`Tags`) and the user profile (`LoginName`, `DisplayName`). Offscript reads
the caller address from the last `X-Forwarded-For` entry, which is the
proxy's own. It accepts only addresses in `100.64.0.0/10` and
`fd7a:115c:a1e0::/48`, queries WhoIs, and caches the result.

These headers can be trusted only because **nobody but `tailscaled` can
connect to the socket**. That is enforced twice: by the file mode, and by an
`SO_PEERCRED` uid check on every accepted connection.

### Cost

| Resource | Per app | Fixed |
| --- | --- | --- |
| RSS (measured) | **1.41–1.75 KiB** | one `tailscaled` (≈52 MiB RSS, shared by every app) |
| File descriptors | 1 listening socket | — |
| Threads / tasks | one Tokio accept task, no thread | — |
| WireGuard tunnels, control and DERP connections | 0 | 1 of each, for the node |
| Tailnet device slots | 0 | 1 |
| Per request | 2 `Arc` clones plus a header scan; allocates only when a `Tailscale-*` header must be removed | — |
| Cached WhoIs | +2 µs at p50 (shared `Arc`, header values encoded once) | ≤256 entries × (address + `Arc`) |

The figures come from `measure_isolated_listener_cost` (ignored test,
`--include-ignored --nocapture`), run on this host after a 64-app warm-up.
Three batches of 1,000 apps added **+1,748, +1,416, and +1,412 KiB RSS** and
exactly 1,000 fds each. The per-app memory is the route, the socket path, the
Tokio task, and the reactor registration. Kernel socket objects are not part
of RSS and were not measured. Sequential connect-plus-request round trips
over the Unix socket took **p50 26.0 µs / p99 52.2 µs** for an anonymous app
and **p50 28.3 µs / p99 40.3 µs** with a cached WhoIs identity (2,000
requests each). The first, un-warmed batch measured 12.4 KiB/app; that is
runtime and allocator warm-up, not a per-app cost.

### Scale to zero

The TailVIP, the certificate, and the policy all live in `tailscaled`, which
is always up. A Service stays reachable while its VM hibernates. Only
admitted requests reach `handler`, so a peer the policy rejects (by host,
identity, or ACL) never causes an `L1`/`L2` restore. No transport state lives
inside the guest, so `reset_to_template` and snapshot restore raise no
cryptographic issues (compare Architecture D).

## Architecture B: one Go `tsnet` sidecar hosting N nodes

When every app must be a separate tailnet **machine**, for example on a
tailnet without Services, a ~150-line Go program can run N `tsnet.Server`
instances in one process. Each forwards to `unix:/run/offscript/apps/<app>.sock`.
That saves the Go runtime and binary text N−1 times. Everything else in
`tailscaled` is per node:

* a `LocalBackend` and its full netmap: every visible peer, the DNS config,
  and the packet filter;
* a `wgengine` with a WireGuard device and per-peer state;
* `magicsock`, with its own UDP sockets (IPv4 and IPv6), disco, and endpoint
  discovery;
* a gVisor `netstack` with its own TCP buffers;
* a control long-poll (ts2021, HTTP/2 over Noise) and a DERP connection to
  its home region, each a TLS connection with periodic keepalives;
* logtail buffers, unless disabled.

**Estimate, not measured here:** the measured anonymous memory of a full
`tailscaled` is 25.7 MiB. Of that, the per-node part is roughly
**8–15 MiB per `tsnet` node** at small peer counts, and it grows with
netmap size. Each node also takes a device slot, an auth key (ideally
ephemeral and tagged), and two long-lived TLS connections.

That is acceptable for 5–20 personal apps and impractical for thousands of
tenants. Scale to zero does not help either. Peers can reach a node only
while it is online with control, and a cold start takes a control
registration plus a netmap download (hundreds of milliseconds to seconds),
while the first packet is already waiting. In practice every node runs all
the time. B is the fallback for tailnets where Services cannot be used.

## Architecture C: pure-Rust WireGuard and control-plane multiplexer in the VMM

What Tailscale sends on the wire:

| Plane | Protocol |
| --- | --- |
| Data | standard WireGuard, `Noise_IKpsk2_25519_ChaChaPoly_BLAKE2s`, UDP |
| Path discovery | disco: `TS💬` magic, NaCl-box ping/pong/call-me-maybe over UDP and DERP |
| Relay | DERP: TLS/HTTP upgrade to a framed relay keyed by node public key |
| Control | `ts2021`: Noise IK upgrade on `controlplane.tailscale.com`, then HTTP/2 carrying JSON `RegisterRequest`, `MapRequest`, and streamed, delta-encoded `MapResponse`s, gated by a capability version |

A Rust multiplexer could keep one control session, one DERP connection, and
one WireGuard state per tenant node. It could use `boringtun` for the data
plane, `smoltcp` (already in `crates/unikernel-net`) for TCP, and a
hand-written control client.

* **Memory (estimate):** about 50–150 KiB per tenant at small peer counts.
  That covers WireGuard sessions (a few hundred bytes per peer), the netmap
  (about 1 KiB per peer), TCP and TLS buffers for two connections, and the
  smoltcp sockets in use. It is two orders of magnitude below B.
* **Maintenance:** the control protocol is not a frozen spec.
  `MapRequest`/`MapResponse` change with Tailscale's capability version.
  Headscale documents a compatible subset, and following upstream changes is
  an ongoing cost. Disco, NAT traversal, DERP region selection, the packet
  filter, MagicDNS, and certificate issuance (an ACME DNS-01 challenge through
  control) would all need reimplementing. This is a reimplementation of most
  of `tailscaled`.
* **Scale to zero:** a node still needs its control session (for peer
  updates) and its DERP connection to be reachable. The multiplexer can hold
  these for a hibernated VM and wake it on the first WireGuard packet over
  DERP. That is genuinely lighter than B, but it still means two TLS
  connections per tenant node.

C is worth considering only if Offscript must offer **thousands of distinct
tailnet machines**. Services cannot provide that: they are names on one host
node, not separate machines.

## Architecture D: WireGuard inside the guest (`unikernel-net`)

Terminating WireGuard in Ring 0 inside each tenant VM conflicts with how the
VMs are managed. **The first problem is a security flaw, not a performance
issue:**

* **Nonce reuse after rollback.** WireGuard encrypts each transport message
  with ChaCha20-Poly1305 under the session's sending key, using a 64-bit
  counter as the nonce. A VM snapshotted mid-session and then rolled back
  (`reset_to_template`, `L2` hibernate/resume, or two VMs cloned from one
  template) **resends counter values it has already used, under the same
  key, with different plaintext**. Reusing a ChaCha20 keystream leaks the XOR
  of the two plaintexts. Reusing a Poly1305 one-time key lets an attacker
  forge packets. Rollback also rewinds the receiver's replay window, so
  packets that were already accepted can be replayed. Cloned handshake state
  can also reuse ephemeral keys across clones.
* **Keys go into snapshots.** The node's static private key and its session
  keys end up in every `L1`/`L2` snapshot and `.uksnap` file.
* **Timers do not fit hibernation.** WireGuard rekeys after 120 s and rejects
  a session after 180 s. A VM that hibernated for longer wakes with a dead
  session, and the first request waits for a new handshake.
* **No reachability while hibernated.** A hibernated guest cannot answer
  disco or hold its control and DERP sessions. Something outside the guest
  must do that anyway, which leads back to C.

Avoiding this would need a restore generation counter that discards all
WireGuard state on every resume. `Ring0Net::reset_connections` already does
the same for TLS tickets (see `docs/unikernel-net-backend.md`). Even then the
static key stays in snapshots, and every wake pays a handshake. **Do not
terminate tailnet crypto inside snapshot-restored guests.** In Architecture A
the guest sees plain HTTP from the VMM and holds no transport keys.

## Comparison

| | A: Services + sockets | B: `tsnet` sidecar | C: Rust multiplexer | D: in-guest WireGuard |
| --- | --- | --- | --- | --- |
| Extra RAM per app | **≈1.4 KiB (measured)** | ≈8–15 MiB (estimate) | ≈50–150 KiB (estimate) | guest pages + keys in every snapshot |
| Extra threads per app | 0 | Go goroutines, shared Ms | 0 | 0 |
| Extra connections per app | 0 | UDP sockets + control + DERP | control + DERP | control + DERP from the guest |
| Per-app name and certificate | yes (Service) | yes (node) | yes, but ACME must be built | same as C |
| Per-app policy target | `svc:<app>` | node / tag | node / tag | node / tag |
| TLS terminates in | host `tailscaled` | sidecar | VMM | guest |
| Caller identity | serve headers + WhoIs | `tsnet` WhoIs | own netmap | own netmap |
| Scale to zero (`L1`/`L2`) | **yes, no wake for rejected peers** | no (nodes stay online) | yes, via DERP wake | **unsafe** (nonce reuse) |
| Build and maintenance | done (this branch) | small Go program, Tailscale-maintained | large, tracks an unstable protocol | large and unsafe |
| Separate tailnet machines | no (Services on one node) | yes | yes | yes |

## Security analysis of A

| Threat | Defense |
| --- | --- |
| Internet scan / LAN peer | no TCP listener; the TailVIP accepts only granted ports from granted sources |
| Local non-root process connects to the app | socket mode `0600` (or `0660` for a `tailscaled` group); the parent directory must not be group/world-writable (created `0750`); `SO_PEERCRED` uid allow-list (`[0]` for a root `tailscaled`) closes other peers before a byte is read |
| Bind race (umask window, stale file) | bind under a temporary name, `chmod`, then `rename` into place; a live socket under the name is refused (non-blocking connect probe); a non-socket file is never replaced; on drop only the socket inode this process bound is removed |
| `Host:` header spoofing across tenants | the route comes from the socket, never from `Host`; with `allowed_hosts`, a mismatched host gets `421 Misdirected Request` before dispatch |
| Forged `Tailscale-User-*` / `X-Tailscale-*` | removed on every request. Serve mode keeps only serve's own headers (serve already removed client copies); duplicate logins get `400`. WhoIs mode replaces identity headers with verified values |
| Forged `X-Forwarded-For` | only the last entry (the proxy's) is used, it must be a Tailscale address, and it is trusted only because only `tailscaled` can connect |
| Unauthorized tailnet peer wakes a VM | `TailscaleAclCheck` runs before `handler` (`403`); unknown addresses are cached negatively for 5 s, so they cannot force a LocalAPI query per request |
| `tailscaled` unreachable | requests that need an identity fail closed with `503` |
| Revoked user, stale cache | the tailnet policy is enforced at the packet filter immediately; the Offscript ACL is a second layer whose decisions may lag by up to the 60 s positive TTL (configurable) |
| Funnel | sends no identity headers; do not enable Funnel on an identity-protected app (WhoIs mode still rejects public addresses) |
| Compromised `tailscaled` or host root | out of scope; both are already trusted with every tenant |

## Deployment blueprint (Vaultwarden today, more tenants later)

1. **Policy file.** Generate the snippet with
   `generate_tailscale_service_config("/run/offscript/apps", "<tailnet>.ts.net", "tag:offscript-host", specs)`
   and merge it in:
   ```json
   {
     "tagOwners": { "tag:offscript-host": ["autogroup:admin"] },
     "autoApprovers": { "services": { "svc:vaultwarden": ["tag:offscript-host"] } },
     "grants": [ { "src": ["tag:personal"], "dst": ["svc:vaultwarden"], "ip": ["443"] } ]
   }
   ```
2. **Tag the host.** Re-authenticate the host with
   `--advertise-tags=tag:offscript-host`. A Service host must be tagged, and
   tagging removes the node's user ownership.
3. **Define the Service.** In the admin console (Services → Advertise →
   Define a Service, endpoint `tcp:443`) or through the API.
4. **Socket directory.** For example, systemd
   `RuntimeDirectory=offscript/apps` with `RuntimeDirectoryMode=0750`, owned
   by the `offscript` user. Run Offscript with
   `IsolatedUnixListeners::bind(dir, apps, ListenerOptions { trusted_peer_uids: Some(vec![0]) })`.
   For Vaultwarden, use `IdentitySource::LocalApiWhoIs` with
   `allowed_tags: ["tag:personal"]` and/or `allowed_logins`, and set
   `allowed_hosts` to the `service_urls` entry.
5. **Publish.** As root:
   `tailscale serve --service=svc:vaultwarden --https=443 unix:/run/offscript/apps/vaultwarden.sock`.
   Set Vaultwarden's `DOMAIN=https://vaultwarden.<tailnet>.ts.net`.
6. **Verify.**
   * `tailscale serve status --json` lists the Service.
   * From an allowed device the URL loads. A device without a grant cannot
     even connect.
   * `ss -lntp` shows no Offscript TCP listener.
   * **Check `X-Forwarded-For` once:** point a test Service at a socket that
     prints its request headers (for example
     `socat UNIX-LISTEN:/run/offscript/apps/probe.sock,mode=600 STDOUT`) and
     confirm that serve sends `X-Forwarded-For: <caller 100.x>`. If a future
     release drops it, use `IdentitySource::ServeHeaders` for user callers,
     or `--proxy-protocol` once the listener parses PROXY v2.

Adding an app is one socket, one `serve --service` command, one grant, and no
new process.

## Implementation in this branch

`src/unikernel_tailscale.rs` is built with
`all(feature = "unikernel-vm", feature = "http", target_os = "linux", target_arch = "x86_64")`
and adds no new dependencies (Tokio, hyper, hyper-util, http-body-util,
serde_json, libc).

* `IsolatedUnixListeners::bind(dir, Vec<AppListenerConfig>, ListenerOptions)`:
  validates app names (lowercase DNS labels, so names cannot traverse paths
  and they map 1:1 to `svc:<app>`), checks the directory, and binds with an
  atomic replace of stale sockets. `serve(handler)` runs HTTP/1.1 on every
  socket and returns a `ServeHandle`. A connection is closed after
  `ListenerOptions::idle_timeout` (default 120 s, longer than `tailscaled`'s
  90 s pool timeout) without a request head. `ConnectionSet::drain` finishes
  in-flight requests on shutdown. Socket files
  are removed when the handle is shut down or dropped.
* `handler(AppRequestContext { route, identity }, Request<Incoming>)`. `route`
  is the socket's `AppRoute`; `identity` is `Anonymous`, `ServeHeaders`, or
  `Verified(Arc<TailscalePeer>)`. Rejections (`400`/`403`/`421`/`503`) never
  call it.
* `TailscaleAuthPolicy { identity: IdentitySource, acl: TailscaleAclCheck }`.
  Combinations that cannot be enforced are refused at bind time: serve
  headers without a peer-uid allow-list, tag rules with serve headers, and
  ACLs with no identity source.
* `LocalApiWhoIsClient`: HTTP/1.0 over the LocalAPI socket, with a 2 s
  timeout, a 256 KiB response cap, and a bounded cache (default 256 entries,
  60 s TTL, 5 s for unknown addresses; when full, expired entries are dropped
  first, then the oldest).
* `generate_tailscale_service_config`: Service commands, the single-node
  fallback commands, the policy fragment, and the hostnames to pin.

Tests (`--lib -- unikernel_tailscale`):

1. Two `0600` sockets (`vaultwarden`, `notes`) serve 16 concurrent requests,
   each pinned to its app. `Host: vaultwarden…` on `notes.sock` still reaches
   `notes`; a wrong host on a pinned app gets `421`; the sockets are removed
   on shutdown.
2. A mock `tailscaled.sock` (with one chunked reply and one 404) shows that
   forged identity headers are replaced by WhoIs values, a non-ASCII display
   name is Q-encoded, and results are cached. A tagged device is admitted by
   tag. Unlisted users, unknown, public, and missing addresses all get `403`
   with no handler call. An unreachable LocalAPI errors. Serve-header mode
   accepts an allowed login and rejects a disallowed login, a missing login,
   and duplicate logins.
3. Stale-socket replacement, refusal of a live socket or a non-socket file,
   `0600`/`0660` modes, refusal of an unsafe directory or an unenforceable
   policy, and silent closing of untrusted peer uids.
4. Config generation: commands, policy JSON, and input validation.

**Wired into `offscript vm deploy --unix-dir DIR`** (`src/unikernel_package.rs`,
usage in `docs/unikernel-packaging.md`). There is one
`IsolatedUnixListeners` per deployed app, and the socket set follows hot
reload. The flags map onto this module as follows:
- `--allow-login` and `--allow-tag` become `TailscaleAclCheck`.
- An app with rules, or any app when `--tailscaled-socket` is given, uses
  `IdentitySource::LocalApiWhoIs`. Every other app uses `Anonymous`.
- `--trusted-peer-uid` becomes `ListenerOptions::trusted_peer_uids`.

Its health support, also usable on its own, consists of:
- `ServeHandle::check`: one `lstat` per socket, which detects an unlinked or
  replaced socket file or an ended accept task. `deploy` runs it on each
  health query (nothing runs in the background) and rebinds on a fault, but
  never takes over a path held by another live socket.
- `serve_control_socket` for the `_admin.sock` health endpoint.
- `probe_tailscaled`: backend state, plus the `unix:` targets in
  `serve-config`.
- `LocalApiWhoIsClient::last_error`.

**Still not wired:**
- **`offscript vm serve`** binds a TCP listener in `src/unikernel_vm.rs`. To
  integrate it, call `IsolatedUnixListeners::serve` with a handler that
  forwards to the existing `Dispatcher` by `route.app()`. The admission check
  already runs before any VM is woken.
- **WebSocket upgrades into the VM.** Connections are served
  `with_upgrades()`, but neither `deploy` nor `vm serve` can forward an
  upgrade into a guest yet, so Vaultwarden's live sync does not work.
- **App capabilities.** `Tailscale-App-Capabilities` passes through untouched
  in serve-header mode. Grant-based app capabilities would be a natural next
  step for finer per-user authorization.

### What the host `tailscaled` exposes (verified read-only, v1.104.5)

Checked against this host's daemon (`OperatorUser` is the offscript user) and
the v1.104.5 source:
- **Who can read LocalAPI.** `GET /localapi/v0/status`, `/serve-config` and
  `/whois` answer 200. The source (`ipn/ipnserver/server.go`,
  `actor.Permissions`) grants `PermitRead` to every Unix-socket connection,
  and these three handlers check only `PermitRead`. So any local user who can
  open the socket can read them. The socket here is `0666`. A non-operator
  account was not available to test this. If a future release answers 403,
  the health report shows `serve_config: "unknown: …"` and counts it as
  degraded. Read access then needs root or
  `tailscale set --operator=<user>`.
- **Changing the serve config needs more.** Configuring a `unix:` target needs
  `PermitWrite` and local admin: root, or the operator user who can also run
  `sudo tailscale`. `deploy` never writes the config.
- **Unix target format.** A `unix:` target is stored as the literal string
  `unix:/path`:
  - in `HTTPHandler.Proxy`, under `Web["<host>:<port>"].Handlers["/"]`;
  - for a Service, in `Services["svc:<app>"].Web["<app>.<tailnet>:443"]`;
  - in `TCPPortHandler.TCPForward`.

  Foreground sessions nest whole configs under `Foreground`.
  `probe_tailscaled` searches all of these. The live config on this host has
  no Services and no `unix:` targets, so the Services shape comes from the
  source only.
- **Approval.** `GET /localapi/v0/services` lists the Services this node may
  serve (`{}` here). Its `ServiceDetails` shape is unverified, so the health
  check reports only whether the serve config maps the socket, not whether
  control approved the Service.
- **`tailscaled` pools its connections to our sockets.** The serve reverse
  proxy keeps one `http.Transport` per target, with keep-alive on,
  `MaxIdleConns: 100` and `IdleConnTimeout: 90s`, and dials the socket path
  only when the pool needs a new connection.
  - A socket rebind or an offscript restart leaves idle pooled connections
    pointing at the old listener. Connections accepted before a rebind keep
    working, because the old accept task's connections outlive it.
  - After a restart they are closed. Go's transport normally notices an idle
    connection being closed and dials anew, and it retries idempotent requests
    that fail on a reused connection. A non-idempotent request (a `POST`) that
    races with the close can still fail with a 502. This is inferred from the
    source, not observed.
  - Outside restarts, offscript never closes an idle connection first: its
    idle timeout is 120 s, against the pool's 90 s. Measured locally, an idle
    keep-alive connection is closed at 120.00 s; the ordering against the real
    `tailscaled` pool has not been observed. On shutdown, idle connections
    close at once and requests in flight are allowed to finish.
- **`X-Forwarded-For`** is `Set` (replacing any client value) to the caller's
  address without a port, which is what WhoIs mode relies on.
