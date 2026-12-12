# Unikernel packaging and self-hosted deployment

`offscript vm package | inspect | deploy` (Linux x86_64, `--features unikernel-vm`;
`deploy` also needs `--features http`). Source: `src/unikernel_package.rs`.

```sh
# Build an immutable package: compile, boot once, run $init, capture L1 (+ /nvme).
offscript vm package app.js -o notes.offspkg
offscript vm package vault.wasm -o vault.offspkg --name vault --version 1.32.0 \
    --nvme-size-mb 16 --nvme-seed-dir ./seed --memory-mb 64 --healthcheck /alive \
    --allow-egress 10.0.0.5:5432 --allow-egress '*.example.com'

# Verify every SHA-256 and summarize (sizes, L0 compatibility, limits, /nvme, egress).
offscript vm inspect vault.offspkg [--json]

# Serve many packages behind one listener; packages dropped into --apps-dir hot-reload.
offscript vm deploy --apps-dir ./apps --state-dir /var/lib/offscript \
    --listen 0.0.0.0:8080 [--workers 4] [--default-app notes] [--admin]
curl -H 'Host: vault.localhost:8080' http://127.0.0.1:8080/config

# Or: no TCP port, one Unix socket per app for a host tailscaled (see `--unix-dir`).
offscript vm deploy --apps-dir ./apps --unix-dir /run/offscript/apps --admin
curl --unix-socket /run/offscript/apps/vault.sock http://vault/config
```

## `vm package`

| Input | Package kind | Runs on |
|---|---|---|
| `.js` / `.mjs` (single file), `.ts` (`--mode js`, default) | `l0-script` | the shared ES2025+ `L0` |
| the same with `--node-compat` | `l0-node` | the shared node-compat `L0` |
| `.wasm` / `.cwasm` `--link runtime` Offscript unit (`offscript-runtime:<id>` imports) | `l0-script` / `l0-node` | the matching shared `L0` |
| `.ts --mode native` (`compile_native`), WASI `.wasm`, `.wat` | `standalone-wasm` | a generated Slot 0 pass-through runtime |

JS/TS goes through the same `serve()` / `export default` / `__es.module_host`
analysis as `vm serve`, so the handler is `js-http`, `js-raw` or `script`.
Script packages can be built and inspected, but `deploy` refuses them.

A **standalone** `.wasm` serves HTTP when it exports `offscript.http.dispatch(len) -> i32`,
`memory`, `fs_http_in`, `fs_http_out` and `fs_http_out_len`. The guest's
`HttpPacket` dispatcher writes the request (`vm serve` framing: `L`/`E` text, or
`B` + `u32` head length for non-ASCII bodies) at `fs_http_in`. The module
replies with `STATUS\nname\tvalue\n…\n\nbody`, or `B` + `u32` head length +
head + raw body for binary output.

Two details are synthesized for standalone modules:

- **Init shim.** The guest only enters the request loop after
  `wasi:cli/run@0.2.1#run` returns `0`. If the module lacks that export,
  `package` re-encodes it (code bodies are copied raw) and adds a `run` that
  calls `_initialize` (reactor) or `_start` (command), then returns 0.
  `manifest.init_shim` records which export it called.
- **Pass-through runtime.** Unit imports resolve by name against the Slot 0
  runtime's exports. `package` generates a tiny runtime (about 11 KiB `.cwasm`)
  that imports exactly the unit's function imports (`wasi_snapshot_preview1`,
  `wasi:*`, `unikernel`, …) from the Ring-0 host and re-exports them. Modules
  must define their own memory, tables and globals. Two imports with the same
  name and different signatures are rejected.

Defaults:
- `--name`: the input stem, normalized to a DNS label. Names route requests and
  name state directories.
- `--version`: `0.1.0`.
- Egress: public internet only.
- `--gc-heap-mb`: 2.
- `--memory-mb` (Slot 3): 256 for standalone. L0-linked kinds inherit the
  shared L0's 24 MiB Slot 3 and 2 MiB GC heap; asking for anything else is an
  error, because the L0 snapshot fixes them.
- `--host-fetch`: on, unless `--deny-egress` is set.

**Boot and capture.** Unless `--no-l1` is given, `package` boots the app once:
1. Restore the L0 and attach `/nvme` if configured.
2. Run `$init` until `HC_READY_FOR_REQUEST`, then capture the L1 delta.
   - L0-linked kinds store only the delta over the shared L0.
   - Standalone packages store one self-contained `L0 + L1` layer, so deploy
     hosts need no shared runtime cache for them.
3. If `--healthcheck PATH` is set, serve `GET PATH` on the same VM afterwards.
   A VM error or a status of 500 or above fails the build.

**`/nvme` seeding.**
1. `--nvme-size-mb` creates a sparse image.
2. `--nvme-seed-dir` formats it on the host with the guest's own FAT32 code
   (`offscript-unikernel-nvme`), with the same volume geometry the guest's
   auto-format uses. The directory is then copied in, recursively and in sorted
   order (long names, subdirectories; symlinks and special files are skipped).
3. The section stored in the package is the image **as `$init` left it**,
   read while the VM is parked at the checkpoint (`origin: post-init`). The
   guest's FAT caches and the NVMe controller state in `l1.snap` therefore
   match it exactly.
4. An all-zero image is not stored; the guest formats a blank disk on first use.

## Package format (`OFFSPKG1`, version 1)

```
header   magic "OFFSPKG1" | version u32 | section_count u32            (16 B)
entry*   kind u32 | flags u32 (bit0 = zstd) | offset u64 | stored_len u64
         | raw_len u64 | sha256(stored bytes) [32]                       (64 B each)
section* contiguous, in directory order
trailer  sha256(everything before the trailer) [32]
```

| kind | section | stored as |
|---|---|---|
| 1 | `manifest.json` | raw JSON |
| 2 | `unit.cwasm` | zstd (container) |
| 3 | `l1.snap` | raw: already a zstd `OFFSSNP1` snapshot layer |
| 4 | `nvme-seed.fat.zst` | zstd, streamed in 1 MiB chunks |
| 5 | `runtime.cwasm` | zstd (standalone pass-through runtime) |

The manifest records:
- identity: name, version, kind, handler, source file name and SHA-256
- entry: entry export, call kind, `init_shim`
- runtime: `runtime_id`, and `elf_sha256` / `slot0_sha256` / `l0_sha256` the
  checkpoint was taken on
- limits: `gc_heap_bytes`, `slot3_bytes`, `host_cap_flags`
- config: `env`, `egress_allow`, `egress_deny_all`, `host_fetch`,
  `nvme_size_bytes`, seed statistics, `healthcheck_path`
- L1: page count, whether it is self-contained, whether it carries NVMe state,
  and the first 4 KiB of `$init` console output
- every other section's name, sizes, compression and SHA-256
- `built_at_unix` and `offscript_version`

**Validation by readers:**
- Header and directory: magic and version; at most 16 sections; contiguous
  in-bounds sections with no gaps, overlaps or unindexed bytes; unique kinds;
  a manifest is required.
- `inspect` and `deploy` stream the whole file once (1 MiB buffer) against the
  trailer.
- Each section is checked against its directory digest when it is read.
- The manifest's digest list must match the directory exactly.

Writes go to a temporary file that is renamed into place, so a watched apps
directory never sees a partial package. The `inspect` report shows L0
compatibility with the local cache:
- `ok` when the packaged L1 restores directly;
- `runtime ok, L0 differs` when deploy will re-run `$init` once;
- `incompatible` when the runtime ID differs and the package must be rebuilt.

## `vm deploy`

- **Startup.** Every package is verified and loaded first. The shared L0s
  (script and node-compat) are then materialized once, before the first
  request.
- **Routing**, in order:
  1. the `X-Offscript-App` header;
  2. the `Host` subdomain label (`vault.localhost:8080` → `vault`);
  3. `--default-app`;
  4. the single deployed app.

  Anything else gets a 404, and a reloading app gets a 503. Every path belongs
  to the tenant. `GET /__offscript/health` (`?probe=1` runs each manifest's
  healthcheck) exists only with `--admin`.
- **HTTP handling.** hyper HTTP/1.1 with keep-alive. Requests use the
  `vm serve` ingress framing (binary `B` bodies included). Replies come back
  either whole (flat, binary-safe) or streamed: the head is sent as soon as the
  guest commits it, and body chunks follow over an 8-chunk bounded channel.
- **Lazy, bounded workers.** A tenant's VMs start on its first request, behind
  a per-tenant start lock, so a slow start never blocks a tokio worker. A
  bounded queue (`--queue`, default 256) feeds them; a full queue returns 503.
  Stateless tenants run up to `--workers` warm VMs, which reset to the `L1`
  template after a failed turn. A guest `fetch()` is served in place during
  the turn.
- **Templates.** The packaged `L1` restores directly when:
  - the package's `slot0_sha256` and `l0_sha256` match this host, and
  - there are no `--env` overrides (env is baked in at `$init`), and
  - for `/nvme` apps, the disk is pristine.

  Otherwise a stateless tenant captures an `L1` locally once, and a `/nvme`
  tenant re-runs `$init` on its disk every time it boots.
- **Memory.** Each tenant VM's guest RAM is capped by the package's Slot 3 size
  and its GC heap by `gc_heap_bytes`. There is one VM for a `/nvme` tenant and
  at most `--workers` for others.
- **Hot reload.** The apps directory and the explicit files are polled every
  `--reload-ms` (default 1 s) by length and mtime.
  - A new or changed package is fully verified *before* the old tenant stops.
    During the swap the app answers 503, and the new version starts lazily.
  - A file that fails verification is logged and ignored until it changes;
    the previous version keeps serving.
  - A removed file stops its tenant.
  - Two files claiming the same app name are rejected.

### `--unix-dir`: per-app sockets behind one `tailscaled`

```sh
offscript vm deploy --apps-dir /var/lib/offscript/apps --unix-dir /run/offscript/apps \
    --allow-login vaultwarden:me@example.com --allow-tag vaultwarden:tag:personal \
    --trusted-peer-uid 0 --admin --print-tailscale example-tailnet.ts.net
# as root, once per app:
tailscale serve --service=svc:vaultwarden --https=443 unix:/run/offscript/apps/vaultwarden.sock
```

With `--unix-dir DIR`, `deploy` opens **no TCP port**. Each app gets its own
`DIR/<app>.sock` socket, served by `IsolatedUnixListeners`. The design and the
threat model are in `docs/unikernel-tailscale-isolation.md`.
- **The socket decides the app.** `X-Offscript-App`, `Host` and
  `--default-app` are ignored, so a request on `a.sock` reaches `a` whatever
  its headers say. `/__offscript/health` on an app socket is an ordinary path
  of that app.
- **Files.** Sockets are mode `0600`. `DIR` is created with mode `0750`, and a
  group- or world-writable `DIR` is refused. Sockets are bound under a
  temporary name and renamed into place; a stale socket is replaced, but a
  socket that still accepts connections is never taken over.
- **Hot reload.** The socket set follows the app table. A package added to
  `--apps-dir` gets its socket after the reload pass that loads it, and a
  removed package loses its socket. An app being replaced keeps its socket and
  answers 503 until the new version is up.
- **Bind first.** At startup the sockets are bound before any package is
  loaded or any VM is materialized; only the package manifests are read to
  learn the app names. A request that arrives while the apps load waits and
  is answered once loading is done, instead of being refused. Process start
  to sockets bound: 78–135 ms before, about 3 ms now (measurements below).
- **Connections.** A keep-alive connection is closed after 120 s without a
  request. `tailscaled`'s serve proxy keeps idle pooled connections for 90 s
  (Go `http.Transport`, `IdleConnTimeout: 90s`), so it always closes first
  and never sends a request into a connection we are closing. Hyper uses one
  timer for "idle between requests" and "request head still arriving", so a
  peer that stalls in the middle of a request head is also cut off after
  120 s. The admin socket uses 30 s.
- **Shutdown.** On SIGTERM or Ctrl-C, `deploy` removes the socket files
  (no new connections), closes idle connections, and lets requests in
  flight finish for up to `--shutdown-grace-ms` (default 10 s). Whatever is
  still open then is closed, and the tenants are stopped (flushing `/nvme`).
- **Repair on demand.** Nothing watches the sockets in the background. Each
  health query (below) checks every socket: the path must still name the
  inode that was bound, and the accept task must still run. A socket that was
  unlinked (tmp cleaner, recreated `/run`, an operator's `rm`) or whose task
  ended is rebound during that query. A path now held by another live socket,
  or by a non-socket file, is never taken over: the app is reported
  `unbound` with the reason, and the bind is retried on the next query.
  Point a monitor or a systemd timer at the admin socket to get repair as
  often as you check.

**Access policy**, checked before a tenant's VM is started or woken:

| Flags | Who is served |
|---|---|
| `--unix-dir` only | Any process that can connect (`0600`: this user and root). Client-supplied `Tailscale-*` headers are removed. |
| An `--allow-login` or `--allow-tag` rule applies to the app | Only callers that `tailscaled` WhoIs identifies (from `X-Forwarded-For`) as an allowed login, or as a node with an allowed tag. If `tailscaled` cannot be reached, the request gets 503 (fail closed). An unknown or missing caller gets 403. |
| `--tailscaled-socket PATH` given | Every app requires a verified tailnet identity, even with no rules. |

- **Rule syntax.** `--allow-login [APP:]USER@DOMAIN` and
  `--allow-tag [APP:]tag:NAME`. Without `APP:`, a rule applies to every app.
  The `tag:` prefix is required: `vault:personal` is an error, not a guess.
  `APP` must be a valid app name, and a rule naming an app that is not
  deployed produces a startup warning.
- **Socket path.** WhoIs uses `/run/tailscale/tailscaled.sock` unless
  `--tailscaled-socket` is given. Results are cached (256 entries, 60 s, and
  5 s for unknown addresses). Verified `Tailscale-User-Login` and
  `Tailscale-User-Name` headers replace any client copies.
- **Trust in `X-Forwarded-For`.** The WhoIs address comes from
  `X-Forwarded-For`, so it is only as trustworthy as the set of processes
  that can connect. `--trusted-peer-uid 0` (repeatable) closes connections
  from any uid other than a root `tailscaled` before a byte is read.
- **Rejected combinations.** The rule flags, `--tailscaled-socket`,
  `--trusted-peer-uid` and `--check-tailscale` are rejected without
  `--unix-dir`, because the TCP listener would silently ignore them.
  `--listen` together with `--unix-dir` is also rejected.

**Health and monitoring.** With `--admin`, the health JSON is served only on
`DIR/_admin.sock` (mode `0600`, `GET /__offscript/health`). It is never
reachable through an app socket, and its name cannot collide with an app,
because app names contain no `_`. Use it as a systemd or monitor check:

```sh
curl -fsS --unix-socket /run/offscript/apps/_admin.sock http://localhost/__offscript/health
```

It returns 200 when everything is healthy and 503 when anything is degraded,
and runs its checks when queried; `?app=NAME` checks one app (404 for an
unknown name).
- **`ready`** is false while the apps are still loading at startup.
- **Per app,** it adds `socket: {path, state, repaired, error}`. The state is
  `ok` or `unbound`. `repaired` names the fault fixed by this query
  (`socket file missing`, `accept task ended`, `earlier bind failed`, …).
  Each repair is logged once.
- **`tailscale` block.** When a `tailscaled` socket is in use (rules or
  `--tailscaled-socket`), or with `--check-tailscale`, the query reads
  `GET /localapi/v0/status?peers=false` and `GET /localapi/v0/serve-config`
  (2 s timeout; the result is reused for 5 s so a tight monitor loop does not
  load `tailscaled`). It only reads; it never reconfigures Tailscale. The
  block contains:
  - `backend_state`;
  - `published.<app>`: whether some serve or Services handler proxies to
    `unix:DIR/<app>.sock`, or `null` when the config is unreadable;
  - `checked_at`, `error` and `problems`;
  - `last_whois_error`: the time and message of the last failed WhoIs.

  The block is unhealthy when `tailscaled` cannot be reached, the backend is
  not `Running`, an app is not published, or the serve config cannot be read
  (unknown never counts as healthy). The admin socket cannot repair itself:
  if it is gone, the failing health check is the signal.

`--print-tailscale TAILNET` prints:
- the `tailscale serve --service` commands;
- the single-node fallback commands (one HTTPS port per app, numbered from
  8443 in app order at startup);
- a policy fragment;
- the app URLs.

An app's grant sources are its `--allow-login`/`--allow-tag` rules, or
`autogroup:member` when it has none.

### Persistent `/nvme` per tenant

The default backend is `<state-dir>/<app>/nvme.img`:
- `--state-dir` defaults to `$XDG_STATE_HOME/offscript/deploy` or
  `~/.local/state/offscript/deploy`.
- On first deploy the image is created sparse from the seed. Only non-zero
  4 KiB blocks are written: about 5 blocks for the 16 MiB vault test volume.
- It is reused across restarts and package versions. Shrinking is refused.
- It is an ordinary FAT32 image that the host can mount or inspect.

**The pristine rule.** The guest probes NVMe and caches FAT metadata during
`$init`. Restoring the packaged `L1` over a disk that has changed since then
would leave the guest with stale caches. So `<app>/state.json` records
`{package_sha256, pristine}`:
- `pristine` is set to `false` before the tenant serves.
- It is set back to `true` at clean shutdown only when the disk was pristine
  at boot and saw no NVMe writes.
- Only a freshly seeded or pristine disk uses the packaged `L1`. Every other
  boot restores the L0, attaches the disk and runs `$init`; for the WAT test
  app that is about 35 ms.

**Single writer.** A `/nvme` tenant runs exactly one VM and never rewinds RAM
over its disk. After a failed turn it flushes the disk, drops the VM and boots
a fresh one through `$init`; if the crashed VM cannot hand back a quiesced
controller, the backend is reopened. Disks are flushed at shutdown and
whenever a tenant is stopped or reloaded.

**Custom backends.** `DeployServerBuilder::with_nvme_backend_factory` replaces
the image file with any `NvmeBlockBackend`: object store, LSM, replicated log,
and so on.

```rust
DeployServerBuilder::new(opts)
    .with_nvme_backend_factory(|req: &NvmeDiskRequest<'_>| {
        let (mut store, fresh) = MyObjectStore::open(req.app, req.size_bytes)?;
        if fresh {
            req.seed_into(&mut store)?; // one commit_batch per non-zero run
        }
        Ok(ProvidedDisk { disk: NvmeDisk::from_backend(store)?, freshly_seeded: fresh })
    })
    .start()
    .await?;
```

### Egress

Guest `fetch()` runs on the host through a per-tenant `reqwest` client. The
tenant's rules are enforced at three points:
- **DNS.** A resolver drops forbidden addresses. Names matched by an allow rule
  keep all their IPv4 addresses; IPv6 is refused unless it is IPv4-mapped and
  allowed.
- **IP-literal URLs** are checked as `IP:PORT` before connecting.
- **Redirects** are re-checked at every hop, up to 10.

Rule syntax:
- Rule forms: `CIDR`, `IP`, `IP:PORT`, `NAME`, `*.NAME` and `NAME:PORT`.
- A `NAME:PORT` rule restricts that name to the listed ports.
- The base policy is public-internet-only: no loopback, private (RFC 1918),
  link-local or metadata ranges.

`--deny-egress` (or `--no-host-fetch`) removes the client entirely: every
`fetch()` is a network error. Responses are read in bounded chunks and capped
at the 1 MiB Slot 2 window.

**Limitation:** a deployed tenant runs on a `WarmVm`, which has no virtio-net
device. Guest TCP sockets (`node:net`, Postgres drivers, …) are therefore
unavailable in `deploy`, and the egress rules govern only host `fetch()`.
A rule such as `10.0.0.5:5432` is recorded and enforced for fetches, but it
grants no socket access.

## Measurements

The following were measured on this host, in debug-profile (`test262`) unit
tests with no other load.

**`package`**

| App | Package size | Timings | Sections |
|---|---|---|---|
| ES2025 notes JS (`serve()`, Map/Set, `toSorted`/`toReversed`) | 438,574 B | compile 31–41 ms, precompile 51 ms, `$init` + L1 34–36 ms, total 148–158 ms | not broken down |
| Vault WAT (standalone, 16 MiB `/nvme`, 2 seed files) | 26,255 B | `$init` + L1 + merge 38–66 ms, seed format + compress 8 ms, total 75–96 ms | see below |

Vault sections, stored / raw:

| Section | Stored | Raw |
|---|---|---|
| `unit.cwasm` | 6,377 B | 18,376 B |
| `runtime.cwasm` | 2,006 B | 10,864 B |
| `l1.snap` (self-contained) | 14,642 B | — |
| `nvme-seed` | 907 B | 16 MiB |

**Tenant start** (first request):

| Case | Start time |
|---|---|
| Packaged L1, stateless JS | 33 ms |
| Packaged L1, JS after hot reload (L0 already materialized) | 5 ms |
| Packaged L1, vault | 9–27 ms |
| Cold `$init` on a used `/nvme` disk, vault | 33–37 ms |

**Custom object-store backend** (vault test), after seeding and one
`POST /data`: 5 objects, 6 backend reads, 5 commits.

**CLI end to end** (`target/test262/offscript`, `--features unikernel-vm,http`):

- `vm package hello.js` (`export default { fetch }`): 419.7 KiB (`unit.cwasm`
  115 KiB zstd, `l1.snap` 303 KiB with 463 pages), 160 ms total, plus a
  one-time 1.0 s `L0` prewarm on an empty cache.
- `vm package vault.wat --nvme-size-mb 16 --nvme-seed-dir`: 25.5 KiB, 84 ms.
- 2000 sequential keep-alive `curl` requests on one connection:

  | Server | Time for 2000 requests | Per request |
  |---|---|---|
  | `vm deploy` | 379–397 ms | about 190 µs |
  | `vm serve --spsc-spin-us 0`, same app | 391–404 ms | about 200 µs |

  The guest turn is about 26 µs of `KVM_RUN`; the rest is HTTP and curl. So
  routing, queueing and the egress-filtered fetcher add no measurable cost
  over `vm serve`'s classic path.
- Hot reload: a new version in `--apps-dir` was serving within one 200 ms poll
  (the new tenant started in 5.5 ms). A corrupt file in the directory was
  logged and ignored.
- After SIGTERM and a restart, the 5,000-byte `/nvme/data.bin` was served back
  byte-identical (cold `$init` start: 32.6 ms).

**`--unix-dir` vs TCP** (measured 2026-12-11). The setup:
- the `target/test262/offscript` CLI with `--features unikernel-vm,http`;
- a small JS notes app, `--no-watch`, with the server and `curl` sharing
  cores 8–9;
- 2000 sequential keep-alive requests on one connection, after one warm-up
  pass, repeated 5 times per server start and over 2 starts.

| Server | Time for 2000 requests | Per request |
|---|---|---|
| TCP, before this change (HEAD build) | 244–255 ms | about 123 µs |
| TCP, after | 245–247 ms | about 123 µs |
| `--unix-dir`, anonymous | 213–224 ms | about 109 µs |
| `--unix-dir`, WhoIs-verified (real `tailscaled`, cached identity) | 218–221 ms | about 110 µs |

The TCP path is unchanged. The socket path is about 14 µs faster, because
it skips TCP loopback. Admission and the cached WhoIs cost about 1–2 µs.
These figures are lower than the 190 µs above because the host load
differed; compare within this table only. They do not include `tailscaled`'s
own proxy hop, which needs a live tailnet to measure.

**Lifecycle of `--unix-dir`** (measured 2026-12-11, `target/test262/offscript`,
the notes app, `--no-watch`, cores 8–11; "before" is the build with the
1 s socket check and 10 s `tailscaled` poll):

| | Before | After |
|---|---|---|
| Process start to sockets bound (6 runs) | 78–135 ms | 3.0–3.5 ms |
| Process start to first reply | 86–143 ms | 105–117 ms (the request waits for the load) |
| Idle keep-alive connection closed after | 30.00 s | 120.00 s |
| POST in flight at SIGTERM | broken pipe, no reply | `201 Created` |
| Wakeups at rest, 30 s, 1 idle connection open | 31 voluntary context switches | 0 |
| Restart (SIGTERM, exit, start): socket absent, connections refused | 64–122 ms (30–58 attempts at 2 ms) | 23–31 ms (10–14 attempts) |
| Restart: last reply to first reply | 95–122 ms | 95–98 ms |

A restart still leaves a short window without a socket: the old process
removes its socket before it exits, and the new one binds about 4 ms after
starting. `tailscaled` answers callers in that window with 502. Requests that
connect after the bind wait for the apps to load instead of failing. Holding
the socket across restarts would need systemd socket activation, which is
not implemented.

Per app at rest: the socket path, the bound inode, one accept task and the
health bookkeeping. Each health query costs one `lstat` per socket, plus two
LocalAPI requests at most every 5 s when `tailscaled` is checked.

## Remaining costs

- **Memory held per tenant:**
  - while loaded: the compressed `unit.cwasm`, `l1.snap` and seed;
  - once started: the materialized `[L0 + L1]` memfd template.

  L1 pages are decoded only while a tenant starts. Idle tenants are never
  stopped, so a host with many rarely used apps keeps every started template
  resident.
- **Standalone tenants are not deduplicated.** Each one builds its own Slot 0
  image (kernel ELF plus pass-through runtime) even when two packages share a
  runtime, so the kernel image is resident once per tenant.
- **Bodies are copied** once host → Slot 2 for each request, and once guest →
  host for each flat reply or stream chunk (the same as `vm serve`).
- **Turn protocol.** Workers use the classic 1-`VMEXIT` turn, not the SPSC
  ring, so per-request latency matches `vm serve --spsc-spin-us 0`.
- **Lost stack-trace mapping.** `deploy` does not carry the embedded JS source
  map, because the precompiled unit no longer contains it. Guest stack traces
  show unit offsets instead of source locations.
