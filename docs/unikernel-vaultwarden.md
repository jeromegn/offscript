# Self-hosting Vaultwarden on the Offscript unikernel (`.offspkg`)

Vaultwarden, compiled to a single `wasm32-wasip1` module, runs as an
`offscript vm deploy` tenant. The package is stateless: code, the web vault as
a read-only static directory, and a declaration that the app needs a volume
at `/nvme`. SQLite, the RSA signing key and attachments live on the app's
volume, which is created once per app and attached at every start. See the
app / package / volume / instance model in
[unikernel-packaging.md](unikernel-packaging.md#model-app-package-volume-instance).

**Status.** Measured on this host. A package built from the real
`vaultwarden.wasm` with the commands below passes the port's end-to-end check
(`tools/wasm/e2e.py`):
- register, password login, cipher create, a 200 KB encrypted attachment
  round trip, `/api/sync`, refresh token and the admin panel;
- the web vault at `/`.

The file-backed tests below recovered the test data after a graceful
restart, a process kill and package upgrades. Durability depends on the
backend and the SQLite sync policy. On the shared local WAL prototype,
[the current port's default lost acknowledged writes after a process
kill](unikernel-local-wal-vaultwarden.md). The official `bw` CLI 2026.10.1 (login, sync, list,
attachment download, folder create) was verified before packages became
stateless; the request path it exercises did not change, and it was not rerun.

The port itself is described in `UNIKERNEL_WASM.md` on the Vaultwarden branch
`unikernel/wasm`. The package format and `deploy` are described in
[unikernel-packaging.md](unikernel-packaging.md).

The [RustCrypto password hashing update](unikernel-pbkdf2.md) brings
the median password grant to 87 ms with SHA-NI and 221 ms with the
virtual CPU’s SHA bit masked. The older measurement tables below use
the original port.

## From a clean checkout to a running vault

Requirements:
- Linux x86_64 with `/dev/kvm`;
- Rust 1.100 with the `wasm32-wasip1` target;
- Nix, which provides the port's clang and wasi-libc.

```sh
# 1. Offscript CLI and the Ring-0 guest kernel (Offscript checkout).
#    These are the commands used for the measurements below. The guest ELF must
#    be built from crates/unikernel so its .cargo/config.toml applies;
#    `offscript` finds it next to its target directory.
scripts/agent-cargo.sh build --bin offscript --features unikernel-vm,http
(cd crates/unikernel && ../../scripts/agent-cargo.sh build --target x86_64-unknown-none)
OFFSCRIPT=$PWD/target/test262/offscript

# 2. Vaultwarden as wasm32-wasip1 (Vaultwarden checkout, branch unikernel/wasm).
tools/wasm/build.sh            # -> target/wasm32-wasip1/release/vaultwarden.wasm (~2 min)

# 3. The web vault (bw_web_builds release matching the Vaultwarden version).
curl -LO https://github.com/dani-garcia/bw_web_builds/releases/download/v2026.7.0/bw_web_v2026.7.0.tar.gz
echo '002e972bf0d0487ec0324b06d916de33e29de4c29bffd92ee3b843084c300570  bw_web_v2026.7.0.tar.gz' | sha256sum -c
tar xzf bw_web_v2026.7.0.tar.gz          # -> web-vault/ (279 files, 142 MiB)

# 4. Package (stateless; not booted, because it declares a volume).
$OFFSCRIPT vm package target/wasm32-wasip1/release/vaultwarden.wasm -o vaultwarden.offspkg \
    --version 2026.6.0 --volume /nvme:64 --memory-mb 512 \
    --static-dir web-vault::/web-vault --env WEB_VAULT_FOLDER=/web-vault \
    --healthcheck /alive

# 5. Create the app's volume, once. Deploy never creates it.
$OFFSCRIPT vm volume create vaultwarden --size-mb 1024 --state-dir /var/lib/offscript

# 6. Deploy (one listener; the volume is attached at /nvme).
$OFFSCRIPT vm deploy vaultwarden.offspkg --state-dir /var/lib/offscript \
    --listen 127.0.0.1:8080 \
    --env 'vaultwarden:ADMIN_TOKEN=$argon2id$v=19$m=65540,t=3,p=4$...' \
    --env vaultwarden:DOMAIN=https://vault.example.com
```

`--apps-dir DIR` instead of an explicit file enables hot reload: an upgraded
package dropped into the directory replaces the running version on the same
volume. See [Upgrades](#upgrades-and-persistence).

Deploying before step 5 fails with the command to run:

```
error: vaultwarden.offspkg: app `vaultwarden` has no volume `data` (its package requires one
at /nvme, at least 64 MiB); create it with `offscript vm volume create vaultwarden --size-mb 64
--state-dir /var/lib/offscript`
```

A volume smaller than `--volume`'s minimum, or one already attached by
another `vm deploy` (or being destroyed), is refused the same way.

**TLS.** `deploy` serves plain HTTP. Bitwarden clients refuse non-HTTPS
servers (the CLI fails with "Insecure URL not allowed"), so put a TLS reverse
proxy in front and set `DOMAIN` to its public `https://` URL. The `bw` run
above went through a local TLS proxy.

### Environment

| Variable | Where | Notes |
|---|---|---|
| `WEB_VAULT_FOLDER=/web-vault` | `package --env` | Must match the `--static-dir` guest path. The port's default is `/nvme/web-vault/`. Not a secret. |
| `ADMIN_TOKEN` | **`deploy --env vaultwarden:...`** | Secret: never `package --env`. Prefer an Argon2 PHC string: command lines are visible in `ps`, and a plain token makes Vaultwarden print a warning. Unset = admin panel disabled. |
| `DOMAIN` | `deploy --env` | Public URL. Attachment and email links are built from it. |
| `SIGNUPS_ALLOWED`, `INVITATIONS_ALLOWED`, `PASSWORD_ITERATIONS`, … | `deploy --env` | Any Vaultwarden setting. Deploy-time env does not change the package. |
| `LOG_FILE=/nvme/data/vaultwarden.log` | either | Logs written during requests go there. Boot logs always appear on `deploy`'s stderr as `[vaultwarden] ...`. |
| `VW_UNIKERNEL_DISPATCH_LOG=stdout` | either | Request-time logs on `deploy`'s stderr. `deploy` now splits them off the reply. |

### SQLite durability

The port at `1619723` uses SQLite WAL and defaults to `synchronous=NORMAL`
on the request connection. To make the vault request a durable flush at
commit, include this argument on every deploy using that port, including
after restart. Keep any other required initialization statements.

```sh
--env 'vaultwarden:DATABASE_CONN_INIT=PRAGMA locking_mode = EXCLUSIVE; PRAGMA temp_store = MEMORY; PRAGMA synchronous = FULL;'
```

The [shared local WAL](unikernel-local-wal.md) can hold unflushed sectors
in deploy's memory. Killing the process discards them before Greff receives
them. A durable Greff peer or a quorum cannot recover a write it never saw.

Data lives under `/nvme/data` in the guest. Stop deploy cleanly before
copying the volume for backup. With the file backend, copy the full FAT32
image at `<state-dir>/vaultwarden/volumes/data/volume.img`. Copying
`db.sqlite3` alone can omit committed rows in `db.sqlite3-wal`, the RSA
key and attachments. With the shared local WAL backend, preserve the peer
and object directories together as described in the storage guide.

## What had to change

These are the differences between the port's own host harness (`vw-offscript`)
and `vm package` / `vm deploy`, and where each was fixed.

| Gap | Symptom with the stock pipeline | Fix (Offscript, general) |
|---|---|---|
| **No `argv[0]`.** Standalone packages without `--env` got an empty argv. | `$init` panicked in `pico_args::Arguments::from_env` ("removal index (is 0) should be < len (is 0)"). | Standalone WASI packages always get `argv = [<app name>]`. |
| **Web vault location.** The harness mounted a host directory (`--dir`). Packages had no equivalent. | `$init` exited with "Web vault is not found at '/nvme/web-vault/'". | `vm package --static-dir HOST::GUEST`: a `static-files` section, extracted per package version by `deploy` and mounted **read-only** (new `WasiConfig::read_only_preopens` in the VMM, `EROFS` on every mutating operation). |
| **Instance secrets in the artifact** | See [Secrets](#secrets-and-state). | Stateless packages: no disk in the package; app volumes. |
| **`$init` logs lost.** `deploy` discarded the boot console, and `run_to_l1_checkpoint` returns only flushed bytes. | Startup errors were invisible. | Cold boots print `[app] line` to stderr, including the unflushed tail recovered from the output page. |
| **Request-time logs corrupt replies.** Guest stdout during a turn precedes the reply in the console buffer. | A flat reply with a log line in front was served as `200 text/plain` containing log and head. | `deploy` finds the reply head after the log lines, prints the lines, and serves the reply. |
| Guest RAM | Default 256 MiB. | `--memory-mb 512`, as in the harness. Vaultwarden touched about 10 MiB of it in these runs. |

Nothing had to change in the port. Exports, the boot protocol (`wasi:cli/run`
already present, so there is no init shim), the HttpPacket ABI and the
`/nvme` layout matched as they were.

## Secrets and state

**Originally** (measured): `vm package` booted Vaultwarden once and stored
`/nvme` as `$init` left it, together with an L1 that had read it. The package
therefore contained `/nvme/data/rsa_key.pem`, the RSA-2048 key that signs
every login JWT, plus an initialized `db.sqlite3`. Two deployments of one
package had byte-identical keys, so anyone holding the package, or another
deployment of it, could mint valid access tokens for every deployment.

**Now** a package cannot carry a disk at all. `--volume /nvme:64` records only
a requirement. A native Wasm package is never booted at package time and
has no `l1.snap`. Every start boots the VM fresh (no base snapshot, no
restore) and runs `$init` with the app's volume attached. On the first start
it generates that app's RSA key and runs the migrations on the volume.

Verified on the real package:
- The 49.2 MiB file holds exactly four sections: manifest, `unit.cwasm`,
  `runtime.cwasm` and `static-files`, with no unindexed bytes. Decompressed,
  they contain no FAT32 boot sector and no PEM key. "SQLite format 3" and
  "db.sqlite3" occur only as string constants in the code.
- Two apps deployed from the same package (two state directories, two
  volumes) have different `rsa_key.pem` files. Neither key's bytes occur in the
  decompressed package.

**`ADMIN_TOKEN` and other secrets** must be passed as `deploy --env`.
Package-time `--env` values are stored in plain text in `manifest.json`.
`package` now warns about names containing `TOKEN`, `SECRET`, `PASSWORD`,
`PRIVATE`, `API_KEY` or `CREDENTIAL`.

## Upgrades and persistence

All of these were run against the real module with `tools/wasm/e2e.py`
(`setup` on the old state, `verify` after the change). v2 was a rebuild with an
extra probe migration (`2026-12-11-120000_offscript_upgrade_probe`), packaged
as `--version 2026.6.1`.

| Scenario | Result |
|---|---|
| Graceful stop (SIGTERM) + `deploy` again | `verify` PASS. Start on the existing volume: 218 ms. |
| `kill -9` + `deploy` again | `verify` PASS. Start: 333 ms. The kernel released the attach lock with the process. In this file-backed test a guest `fsync` triggered NVMe Flush and host `fdatasync`. The current SQLite WAL default can commit without a flush. |
| A second `vm deploy` on the same state dir while the first runs | Refused: "volume `data` of app `vaultwarden` is attached by another process (pid …)". `vm volume destroy` is refused the same way. The first keeps serving. |
| Hot reload: v2 moved over the v1 file in `--apps-dir` (default 1 s poll) | Served by v2 1.44 s after the swap (poll, verification of the 49 MiB file, start). v2 start: 277 ms. `verify` PASS. Probe migration present, user and cipher kept. |
| Restart into v2 (explicit file) | Before: last migration `20261007120000`, no probe table. After: `20261211120000`, probe table present, `verify` PASS. Start: 222 ms. |
| `--unix-dir` (v2, same volume) | `curl --unix-socket …/vaultwarden.sock http://vaultwarden/alive`: 200. Start: 240 ms. |

On upgrade, the static directory is re-extracted only if its contents
changed (`static-<sha16>` is keyed by the section digest). The old version's
directory is removed once the new version starts.

## Measurements

These were taken on this host: a 7950X, with Offscript built by
`agent-cargo.sh` (the optimized `test262` profile), a 1 GiB `/nvme` and 512
MiB of guest RAM. "VM time" is `KVM_RUN` time per turn. It was measured with a
temporary trace line in `run_turn`, which is not committed. "Wall" is
client-side time from `e2e.py bench` (Python, keep-alive, n = 300).

**Package**

| Item | Value |
|---|---|
| `vaultwarden.wasm` build | 119 s (fat LTO, incremental after one migration was added) |
| `vm package` total | 2.57 s wall: precompile 1.68 s, standalone L0 base 0.12 s, web-vault archive 0.37 s, rest is `unit.cwasm` zstd. No boot: 3.36 s when packaging still ran `$init` and the healthcheck. The standalone L0 base is gone too (2.4 ms in its place, reading the kernel ELF for `elf_sha256`). |
| Package size | **49.2 MiB**. `unit.cwasm` 17.6 MiB (54.2 MiB raw), `static-files` 31.6 MiB (142.3 MiB raw: 279 files, 81 dirs), runtime 2.9 KiB. No disk, no L1. |
| `zstd` level for `unit.cwasm` (measured offline) | 3 (used): 17.5 MiB, 0.43 s. 9: 15.4 MiB, 0.62 s. 19: 13.7 MiB, 12.4 s. |

**Start** (first request includes the start)

Five runs per case, deploy pinned to cores 12–13 with a host load average of
5–7 (other agents were building). The time is from the first request to its
`/alive` reply, which includes the start; the process also spends about
90 ms loading the package before it listens.

| Case | Fresh boot (now) | Per-start L0 capture + restore (before) |
|---|---|---|
| New volume (extract web vault, first `$init`: RSA keygen + migrations) | 1,408–2,073 ms | 1,676–3,189 ms |
| Existing volume (`$init` on it) | 71.7–72.2 ms | 233–275 ms |
| After `kill -9` | 71.6–76.0 ms | 212–541 ms |
| Hot reload to a new version: load, then first request | 122–178 ms, then 70.5–71.4 ms | 133–169 ms, then 245–291 ms |
| `vm volume create --size-mb 1024` | 25 ms, 1.9 MiB allocated | — |

With a new volume the start is dominated by Vaultwarden's own first-run work:
the RSA-2048 key generation and 58 migrations, each about 1 s and both
highly variable.

**Requests** (1 user, 1 cipher with 1 attachment, 1 folder)

| Request | VM time p50 | Exits | Wall p50 / p95 | VW-1 harness: VM / client |
|---|---|---|---|---|
| `GET /alive` | 42 µs | 1 | 0.24 / 0.26 ms | 37 µs / 0.19 ms |
| `GET /api/config` | 49 µs | 1 | 0.24 / 0.29 ms | 55 µs / 0.20 ms |
| `GET /api/sync` | 6.84 ms | 2 | 7.15 / 7.65 ms | 6.0 ms / 6.2 ms |
| `POST /identity/connect/token` (password) | 477 ms | 20 | 460–495 ms | 473 ms |
| `POST /identity/accounts/prelogin` | 0.43 ms | 1 | | |
| `GET /981.*.js` (15.3 MB web-vault bundle) | | | 59 ms | 50 ms / 63 ms |

**Host memory** (`deploy` process, after E2E + bench)

| Item | Value |
|---|---|
| RSS | 150–175 MiB (Pss_Anon 134 MiB). After a start and two requests on an existing volume: 94 MiB now, 173 MiB with the per-start L0 (same steps) |
| Decoded `unit.cwasm` | about 55 MiB, once: the read-only Slot 1 mapping the VM uses (formerly a host copy plus a Slot 1 copy) |
| Guest Slot 3 (Vaultwarden's touched pages; formerly a `memfd` template plus them) | about 10 MiB |
| `offscript` binary text and data | about 18 MiB |
| Volume image after the E2E | 1 GiB apparent, **2.6 MiB allocated** (sparse) |
| Static files on disk | 142 MiB per state dir (one copy per package version, old ones removed) |

**Comparison with VW-1's harness.** Per-request VM time and login cost are the
same within noise. `/api/sync` is about 0.8 ms slower, and this vault has one
more folder (created by `bw`); the cost was not investigated further.

Start on existing data used to look about 100 ms slower than the harness's
"boot → L1 117–125 ms", because `deploy` also captured a standalone L0 and
restored from it on every start. It now boots the kernel directly and is
faster than the harness figure.

## Limits

- **Uploads are capped at about 1 MiB.** Requests larger than
  `SLOT2_INGRESS_MAX_LEN` (1 MiB − 4 KiB) get 413. This caps attachments and
  file Sends. See [below](#raising-the-upload-cap).
- **Not available in the wasm build:** outbound HTTP (icons, HIBP, push,
  SSO), email, WebAuthn and WebSocket notifications (see `UNIKERNEL_WASM.md`).
  Clients sync on login and on manual refresh.
- **One VM per app with a volume.** Requests are serialized. A password login
  occupies the VM for about 0.22 s with guest PBKDF2 at 600,000 iterations.
- **PostgreSQL** is out of scope: it needs guest TCP sockets.

## Raising the upload cap

Where the cap comes from:
1. **ABI.** The ingress window is `0x3000_1000..0x3010_0000`
   (`SLOT2_INGRESS_MAX_LEN`, `crates/unikernel-abi`). The host-call response
   window follows it directly, inside Slot 2's single 2 MiB hugepage. That
   page's page-table entries are frozen into every L0/L1.
2. **Host.** `serve_request_streaming` and the SPSC producer refuse anything
   larger, and `vm serve` / `vm deploy` return 413.
3. **Guest kernel.** It clamps to the same constant and copies the request to
   the module's `fs_http_in`. It does not check that buffer's size.
4. **Port.** It allocates a 1 MiB `fs_http_in` buffer.

Options, with their costs:

- **Enlarge the window.** This breaks the ABI and forces recapturing every
  snapshot. It also adds a buffer-size handshake, because the guest copies
  without a bound. The module would keep a maximum-size buffer resident
  forever, since a tenant with a volume never rewinds RAM. **Not recommended.**
- **Body as per-request stdin.** **Recommended: smallest.**
  - The mechanism already exists: `HOST_OP_WASI_STDIN_READ` serves
    `WasiConfig.stdin`, and the guest's `fd_read(0)` pulls it in 512 KiB host
    calls.
  - **Host side, about 100 lines:** `WarmVm::set_request_stdin(body)` (which
    resets the read position), plus a manifest opt-in. `deploy` then keeps
    large bodies off the ingress, sends `x-offscript-body-stdin: <len>`, sets
    stdin before the turn and drops it afterwards.
  - **Port side, about 10 lines:** read exactly `<len>` bytes from stdin into
    the Rocket request body.
  - No ABI change, no guest rebuild, and existing L1s stay valid.
  - **Cost:** 2 VM exits per MiB, and three copies per chunk. Host memory is
    the number of queued jobs times the body cap, so cap it (for example
    64–128 MiB) or spool to a file. Guest memory peaks at about 2× the body:
    Rocket's `set_body` copies it. Linear memory never shrinks, so
    `--memory-mb` must cover baseline + 2× the largest upload.
- **Spool to a host file behind a read-only preopen.** Bounded host memory,
  but adding a preopen shifts the module's cached WASI fd numbers, so every
  package needs it from `$init` on. About 150 lines.

The stdin option was not implemented here. It changes `deploy`'s request and
worker path, which another branch (the `--unix-dir` work) is rewriting, and
it needs a port change and a memory-cap decision.

## Remaining costs and next steps

- **Duplicated unit code.** The 54 MiB `unit.cwasm` is resident twice per
  running tenant, once on the host and once in guest Slot 1. Keeping the host
  copy zstd-compressed (17.6 MiB) and decoding it only for a cold boot would
  save about 37 MiB per tenant, at about 0.1 s per boot.
- **Package size.** zstd level 9 would trim 2 MiB for +0.2 s of packaging.
- **Static files on disk.** Each state dir gets its own extracted copy.
  Content-addressed sharing across tenants is safe now that the mount is
  read-only, but it is not implemented.
- **`ADMIN_TOKEN` on the command line.** `deploy` has no `--env-file` yet.
  Use an Argon2 hash, not the plain token.
