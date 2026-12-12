# Unikernel packaging and self-hosted deployment

`offscript vm package | inspect | deploy | volume` (Linux x86_64,
`--features unikernel-vm`; `deploy` also needs `--features http`). Sources:
`src/unikernel_package.rs`, `src/unikernel_volume.rs`.

## Model: app, package, volume, instance

- **App.** The deployment identity: a name (a DNS label) that routes requests
  and owns volumes and deploy-time config (`--env APP:KEY=VAL`). An app
  outlives its package versions.
- **Package** (`.offspkg`). A stateless release: code, read-only static files
  (`--static-dir`), env defaults, and at most a volume *requirement*
  (`--volume /nvme[:MIN_MB]`). A package never contains disk bytes, a
  formatted image or `$init` state from a volume. Data can only be baked into
  a package by compiling it into the app, and that is not encouraged.
- **Volume.** Storage owned by an app, created explicitly with
  `offscript vm volume create`, formatted on the host, and attached by the
  runtime's NVMe layer when an instance starts. It is independent of package
  versions: upgrades run against the same volume.
- **Instance.** A running unikernel for an app, with the app's volume
  attached when its package requires one.

```sh
# A stateless package: compile, boot once, run $init, capture the L1 snapshot.
offscript vm package app.js -o notes.offspkg

# A package that needs storage declares it; it is not booted at package time.
offscript vm package vault.wasm -o vault.offspkg --name vault --version 1.32.0 \
    --volume /nvme:64 --memory-mb 64 --healthcheck /alive \
    --allow-egress 10.0.0.5:5432 --allow-egress '*.example.com' \
    --static-dir ./web::/web

# Verify every SHA-256 and summarize (sizes, L0 compatibility, limits, volume, egress).
offscript vm inspect vault.offspkg [--json]

# Create the app's volume (never implicit), then deploy.
offscript vm volume create vault --size-mb 1024 --state-dir /var/lib/offscript
offscript vm volume list --state-dir /var/lib/offscript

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
- **`argv[0]`.** Standalone modules always get `argv = [<app name>]`, because
  WASI programs (Rust `std::env::args`, argument parsers, C `main`) expect it.
  This turns on host WASI data (`HOST_CAP_WASI_FS`), so `args_*`, `environ_*`
  and `fd_prestat_*` cost one host call each, once, at `$init`.

**Static directories.** `--static-dir HOST_DIR::GUEST_PATH` (repeatable, up to
16) archives a host directory into the package (`static-files` section, zstd)
and mounts it **read-only** at `GUEST_PATH` through the host-call WASI preopen
machinery:
- Creating, truncating, appending, renaming, unlinking or making directories
  under it fails with `EROFS`. Opening with write rights opens read-only.
- Guest paths must be absolute and normalized, and cannot be `/nvme`, `/tmp`
  or `/dev`. Regular files and directories are archived in sorted order;
  symlinks and special files are skipped.
- `package` mounts the host directory itself for `$init` and the healthcheck.
- `deploy` streams the section once per package version into
  `<state-dir>/<app>/static-<sha16>/`, checking the digest and length while it
  extracts. Only a complete extraction is renamed into place. When a new
  version starts, the previous version's directory is removed. The section is
  never held in memory.
- Reads are host calls of up to 512 KiB each. Vaultwarden's 15 MB web-vault
  bundle is served in about 59 ms wall time.
- Static files belong in the package, not on a volume: they are versioned with
  the code, while a volume's contents belong to the app and survive upgrades.

**Volume requirement.** `--volume [NAME=]/nvme[:MIN_MB]` declares that the app
needs its volume attached at `/nvme`, at least `MIN_MB` large. `NAME` defaults
to `data`. The manifest holds a list (`volumes`) so named volumes and other
mount points can be added later; today a package can declare at most one, and
only at `/nvme`. The package stores only this requirement.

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

**Boot and capture.** Unless `--no-l1` is given or the package declares a
volume, `package` boots the app once:
1. Restore the L0.
2. Run `$init` until `HC_READY_FOR_REQUEST`, then capture the L1 delta.
   - L0-linked kinds store only the delta over the shared L0.
   - Standalone packages store one self-contained `L0 + L1` layer, so deploy
     hosts need no shared runtime cache for them.
3. If `--healthcheck PATH` is set, serve `GET PATH` on the same VM afterwards.
   A VM error or a status of 500 or above fails the build.

**The snapshot rule.** A package that declares a volume gets **no**
post-`$init` snapshot, and it is not booted at package time. Its `$init`
belongs with the app's volume (Vaultwarden generates its RSA signing key and
runs its migrations there), so `deploy` runs `$init` at every start with the
volume attached. The healthcheck path is still recorded for `deploy`'s probes.
A stateless package keeps the packaged snapshot and its fast start.

An `L1` still carries whatever `$init` computed in RAM, including any
user-space PRNG state, and every worker restored from it shares that state.
Generate secrets per request, with `random_get` after `$init`, or on a volume.

Package-time `--env` values are stored in the manifest, and in the `L1` when
there is one. `package` warns about names that look like credentials
(`*TOKEN*`, `*SECRET*`, `*PASSWORD*`, …). Pass those at deploy time:
`vm deploy --env APP:KEY=VAL`. Deploy-time env overrides already disable the
packaged `L1`.

## Package format (`OFFSPKG1`, version 2)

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
| 4 | retired (format 1 `nvme-seed`); rejected | — |
| 5 | `runtime.cwasm` | zstd (standalone pass-through runtime) |
| 6 | `static-files` | zstd `OFFSTAT1` archive (`--static-dir`) |

The manifest records:
- identity: name, version, kind, handler, source file name and SHA-256
- entry: entry export, call kind, `init_shim`
- runtime: `runtime_id`, and `elf_sha256` / `slot0_sha256` / `l0_sha256` the
  checkpoint was taken on
- limits: `gc_heap_bytes`, `slot3_bytes`, `host_cap_flags`
- config: `env`, `egress_allow`, `egress_deny_all`, `host_fetch`, `volumes`
  (name, mount, `min_size_bytes`), `static_dirs` (guest path, file/dir counts,
  bytes), `healthcheck_path`
- L1: page count, whether it is self-contained, and the first 4 KiB of
  `$init` console output
- every other section's name, sizes, compression and SHA-256
- `built_at_unix` and `offscript_version`

**Validation by readers:**
- Header and directory: magic and version; at most 16 sections; contiguous
  in-bounds sections with no gaps, overlaps or unindexed bytes; unique kinds;
  a manifest is required.
- Version 1 files are rejected with a message to rebuild them: they could
  carry an `/nvme` disk image. There is no compatibility path.
- The manifest declares at most one volume, at `/nvme`. A package that
  declares one must have no `l1.snap`, and a packaged `l1.snap` must not hold
  NVMe controller state.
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
- **Guest logs.** The console output of every cold boot (`$init`) is printed
  to stderr as `[app] line`, including the unflushed tail still in the output
  page at the checkpoint. For `offscript.http.dispatch` apps, stdout/stderr
  written during a turn lands in front of a flat reply in the same console
  buffer. Deploy prints those lines the same way and serves only the reply
  that follows them. Without this, any log line would corrupt the response.
  Streamed (large) replies drop such output.
- **Lazy, bounded workers.** A tenant's VMs start on its first request, behind
  a per-tenant start lock, so a slow start never blocks a tokio worker. A
  bounded queue (`--queue`, default 256) feeds them; a full queue returns 503.
  Stateless tenants run up to `--workers` warm VMs, which reset to the `L1`
  template after a failed turn. A guest `fetch()` is served in place during
  the turn.
- **Templates.** A stateless package's `L1` restores directly when:
  - the package's `slot0_sha256` and `l0_sha256` match this host, and
  - there are no `--env` overrides (env is baked in at `$init`).

  Otherwise a stateless tenant captures an `L1` locally once. A tenant with a
  volume restores the L0, attaches its volume and runs `$init` every time it
  boots.
- **Memory.** Each tenant VM's guest RAM is capped by the package's Slot 3 size
  and its GC heap by `gc_heap_bytes`. There is one VM for a tenant with a
  volume and at most `--workers` for others.
- **Hot reload.** The apps directory and the explicit files are polled every
  `--reload-ms` (default 1 s) by length and mtime.
  - A new or changed package is fully verified, and its volume checked (it
    exists, is large enough, and can be locked), *before* the old tenant
    stops. During the swap the app answers 503, and the new version starts
    lazily on the same volume.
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
- **Self-repair.** Every second, even with `--no-watch`, every socket is
  checked: the path must still name the inode that was bound, and the accept
  task must still run. A socket that was unlinked (tmp cleaner, recreated
  `/run`, an operator's `rm`) or whose task ended is rebound. A path now held
  by another live socket, or by a non-socket file, is left alone; the app is
  reported unhealthy and the bind is retried every second. The check costs
  one `lstat` per socket and allocates nothing when all is well.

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
  `--trusted-peer-uid` and `--tailscale-check-ms` are rejected without
  `--unix-dir`, because the TCP listener would silently ignore them.
  `--listen` together with `--unix-dir` is also rejected.

**Health and monitoring.** With `--admin`, the health JSON is served only on
`DIR/_admin.sock` (mode `0600`, `GET /__offscript/health`). It is never
reachable through an app socket, and its name cannot collide with an app,
because app names contain no `_`. Use it as a systemd or monitor check:

```sh
curl -fsS --unix-socket /run/offscript/apps/_admin.sock http://localhost/__offscript/health
```

It returns 200 when everything is healthy and 503 when anything is degraded.
- **Per app,** it adds `socket: {path, state, error}`. The state is one of
  `ok`, `missing`, `replaced`, `inaccessible`, `accept-task-ended` or
  `unbound`, checked when the report is built.
- **`tailscale` block.** When a `tailscaled` socket is in use (rules or
  `--tailscaled-socket`), or with `--tailscale-check-ms MS`, one task polls
  LocalAPI every 10 s (or every `MS`) with a 2 s timeout. It reads
  `GET /localapi/v0/status?peers=false` and `GET /localapi/v0/serve-config`
  and only reports; it never reconfigures Tailscale. The block contains:
  - `backend_state`;
  - `published.<app>`: whether some serve or Services handler proxies to
    `unix:DIR/<app>.sock`, or `null` when the config is unreadable;
  - `checked_at`, `error` and `problems`;
  - `last_whois_error`: the time and message of the last failed WhoIs.

  The block is unhealthy when `tailscaled` cannot be reached, the backend is
  not `Running`, an app is not published, or the serve config cannot be read
  (unknown never counts as healthy).
- **Logging.** Transitions are logged once each: a socket fault, a rebind,
  each new bind error and the recovery, and every change in the `tailscale`
  summary.

`--print-tailscale TAILNET` prints:
- the `tailscale serve --service` commands;
- the single-node fallback commands (one HTTPS port per app, numbered from
  8443 in app order at startup);
- a policy fragment;
- the app URLs.

An app's grant sources are its `--allow-login`/`--allow-tag` rules, or
`autogroup:member` when it has none.

### App volumes

`offscript vm volume` manages them; `vm deploy` only attaches them.

```sh
offscript vm volume create <app> --size-mb MB [--name NAME] [--state-dir DIR] [--json]
offscript vm volume list [<app>] [--state-dir DIR] [--json]
offscript vm volume destroy <app> [--name NAME] --yes [--state-dir DIR]
```

- `--state-dir` defaults to `$XDG_STATE_HOME/offscript/deploy` or
  `~/.local/state/offscript/deploy`, the same as `vm deploy`.
- Layout of the file backend:

  ```
  <state>/<app>/volumes/<name>/volume.json   name, size_bytes, format, created_at_unix
  <state>/<app>/volumes/<name>/volume.img    sparse NVMe namespace, FAT32
  <state>/<app>/volumes/<name>.lock          exclusive attach lock (flock)
  ```

- `create` builds the volume in a dot-directory, formats the image with the
  guest's own FAT32 code (`offscript-unikernel-nvme`, the geometry the guest's
  auto-format uses), and renames it into place. It refuses an existing volume.
  Sizes are 4 MiB to 1 TiB; a 1 GiB volume takes about 25 ms and 1.9 MiB of
  host disk.
- `destroy` deletes the data, needs `--yes`, and fails while a deploy has the
  volume attached.
- Volumes cannot be resized yet. To grow one, destroy it and create it again,
  which deletes its data.

**Attach.** When a package requires a volume, `deploy` checks it before the
app's package is accepted (at startup, or on hot reload before the old version
stops):
- **Missing volume:** an error naming the exact `vm volume create` command.
  Deploy never creates a volume, so a mistyped app name cannot silently get
  an empty one.
- **Too small** (below `--volume`'s minimum): an error with both sizes.
- **Attached elsewhere:** see below.

At startup these errors stop `vm deploy`; on hot reload they are logged and the
previous version keeps serving.

**Exclusive attach.** Each volume has a host-local lock file. `deploy` takes
`flock(LOCK_EX | LOCK_NB)` on it when it accepts the app and holds it until
the app is removed or the server stops. A second `vm deploy` on the same state
directory, or `vm volume destroy`, fails with the holder's pid. The kernel
releases the lock when the process exits, `kill -9` included, so there are no
stale locks. A volume backend shared between hosts needs its own lease on top
of this lock.

**Single writer.** A tenant with a volume runs exactly one VM and never
rewinds RAM over its volume. After a failed turn it flushes the volume, drops
the VM and boots a fresh one through `$init`. If the crashed VM cannot hand
back a quiesced controller, the backend is reopened. Volumes are flushed at
shutdown and whenever a tenant is stopped or reloaded.

**Custom backends.** `DeployServerBuilder::with_nvme_backend_factory` replaces
the volume images with any `NvmeBlockBackend`: object store, LSM, replicated
log, and so on. The factory is asked for an app's volume by app and volume
name, and gets the mount and minimum size. A new backend can start blank,
because the guest formats an empty disk on first use. Deploy checks the
returned size against the minimum and still takes the local attach lock.

```rust
DeployServerBuilder::new(opts)
    .with_nvme_backend_factory(|req: &NvmeDiskRequest<'_>| {
        // req.app, req.volume ("data"), req.mount ("/nvme"), req.min_size_bytes
        let store = MyObjectStore::open(req.app, req.volume)?;
        Ok(ProvidedDisk { disk: NvmeDisk::from_backend(store)? })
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
| Vault WAT (standalone, `--volume /nvme:8`, not booted) | 9,981 B | total 42–135 ms (precompile + standalone L0 base) | see below |

Vault sections, stored / raw:

| Section | Stored | Raw |
|---|---|---|
| `unit.cwasm` | 6,377 B | 18,376 B |
| `runtime.cwasm` | 2,006 B | 10,864 B |

Before packages became stateless, the same app was 26,255 B: a 14,642 B
self-contained `l1.snap` and a 907 B compressed 16 MiB seed image.

**Tenant start** (first request):

| Case | Start time |
|---|---|
| Packaged L1, stateless JS | 33 ms |
| Packaged L1, JS after hot reload (L0 already materialized) | 5 ms |
| L0 capture + `$init` with the volume attached, vault (every start) | 34–122 ms |

The vault test used to start from its packaged L1 in 9–27 ms on a pristine
disk, and in 33–37 ms through `$init` on a used one. Every start of an app
with a volume now takes the second path, plus a per-tenant capture of the
standalone L0.

**Custom object-store backend** (vault test), from a blank bucket, after the
guest's format and one `POST /data`: 65 objects, 7 backend reads, 2 commits.

**CLI end to end** (`target/test262/offscript`, `--features unikernel-vm,http`):

- `vm package hello.js` (`export default { fetch }`): 419.7 KiB (`unit.cwasm`
  115 KiB zstd, `l1.snap` 303 KiB with 463 pages), 160 ms total, plus a
  one-time 1.0 s `L0` prewarm on an empty cache.
- `vm package vault.wat` (then with a seed directory, before packages became
  stateless): 25.5 KiB, 84 ms.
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
- Stateless packages are unchanged by the volume model: the notes app starts
  from its packaged L1 in 5.7–7.4 ms in the unit test (6.0–6.4 ms at the
  commit before the change, same host, 2026-12-11) and in 6.1 ms through
  `vm deploy`.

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

**Background costs of `--unix-dir`** (estimated from the code, not measured):
- one `lstat` per socket per second;
- with monitoring on, two LocalAPI requests every 10 s;
- about one socket path, an `Option<String>` and a `ServeHandle` per app.

## Remaining costs

- **Memory held per tenant:**
  - while loaded: the **decoded** `unit.cwasm` (`LoadedPackage::load` uses
    `read_section`) and the stored `l1.snap`. For
    Vaultwarden that is 54 MiB of unit code (17.6 MiB zstd), resident twice
    once the tenant runs: the host copy plus the guest's Slot 1 copy.
    Keeping it compressed would save about 37 MiB per tenant, at about 0.1 s
    of zstd decoding per cold boot. Not changed here;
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
