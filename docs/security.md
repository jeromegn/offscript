# Security

The command line is intended for trusted programs. The Rust embedding API
lets the host set permissions, CPU and memory budgets, and cache policy.
See [Node.js APIs](node-compat.md), [Web APIs](web-platform.md) and
[HTTP startup](http-runtime.md#startup-and-promotion).

The experimental [published Rust SDK](rust-sandboxes.md#publish-once-and-run-in-private-stores)
accepts runtime images and app packages authenticated by a trusted build
service. The two formats use separate authentication domains. Keep publication
keys private and dedicated to this protocol. A compromised key gives an
attacker native code execution on every host that trusts it. Pin the runtime
digest and intended package digest per app revision in trusted deployment
metadata. Limit untrusted source compilation externally at publication time.

The precompiled `Server` verifies images before native deserialization and
rejects incompatible artifacts without recompilation. Published sandboxes
allow `eval` and function constructors by default. Use `allow_eval(false)`
before `build()` to disable dynamic code for an instance, including during
initialization. The server loads the bundled compiler on demand. It runs
in metered Wasm and emits bytecode that stays interpreted and private to
the calling sandbox.

The experimental [restricted Rust SDK](rust-sandboxes.md#meter-compilation-and-execution)
runs the JavaScript and TypeScript frontend in Wasm and uses a separate
Wasm interpreter for execution. Its two explicit import lists are in the
[compiler host](../src/sandbox/restricted/compiler.rs) and
[interpreter host](../src/sandbox/restricted/host.rs). Only the embedded
modules reach the native compiler. The host checks the bytecode envelope and copies it
into private guest memory for interpretation. The dispatcher runs as guest
code and can be modified by the script. Treat every result as untrusted.

The native boundary still includes the pinned Wasmtime fork and its GC,
Cranelift for the fixed modules, the Rust host, and the libraries that
handle guest data. Resource budgets do not cover the whole process.
Use separate processes for mutually hostile workloads that require crash
containment or protection from shared-process side channels.

## 1. Threat model

- **Execution.** Offscript runs bytecode in its interpreter and compiles
  eligible functions to native code through Wasm GC and Cranelift. The
  pinned [Wasmtime fork](https://github.com/jeromegn/wasmtime) supports
  ephemerons and weak references to GC objects.
- **Compilation at runtime.** `offscript serve` enables the compiler for
  source and raw Wasm input. Source can tier up in the serving process.
  The separate [precompiled engine](../src/http/prepared.rs)
  (`engine_for_precompiled`) disables the compiler for trusted native
  modules. Host hooks for dynamic code and author-supplied WebAssembly
  are described in §2.
- **Host permissions.** The default embedding hooks deny filesystem,
  network and environment access. The CLI grants permissions depending
  on the command and flags.
- **Host responsibilities:** OS/container defense in depth (seccomp, namespaces, cgroups, non-root); SSRF/egress filtering on **resolved IPs at connect time** in `start_fetch`/`start_tcp_connect`/`dns_lookup` (hostname checks fail against DNS rebinding); CPU/memory quotas (§3: epochs/fuel, `runtime_charge`, `ResourceLimiter`, `GcHeapPolicy`); and side-channel isolation (≥1 `Store`/sandbox, separate process per trust domain for Spectre-class isolation; enable `SharedArrayBuffer` via `embedding::enable_shared_memory` only if needed—it provides a high-resolution timer).

### Library host vs CLI host

The CLI has no per-program `--allow-*` permission prompts. The file
shorthand and `-e` follow the same permissions as `offscript run`.
Hosts embedding the runtime should also review the [hooks enabled by
default](#2-host-surface-offscriptembeddinghost).

**Serve trusted applications only.** When `offscript serve` recognizes a
Node listener, it reports the choice before running the app. Detected apps
get `NODE_ENV=production`, `HOST`, `HOSTNAME` and `PORT`. Runtime file reads
and dynamic module loads are limited to the project. The root is the working
directory when it contains the entry, otherwise the entry's directory.
The CLI avoids using your home or filesystem root as a project root.
Keep credentials outside the project. The file view blocks reads of
`.env`, `.env.*`, `.git`, `.ssh`, `.npmrc` and the configured TLS key.
Writes and direct DNS lookups are disabled.

These defaults limit accidental access. The compiler can still load local
dependencies, paths assume a trusted project tree, and outbound HTTP can
reach private services. Separate workers share host permissions.
Use `--fetch` to disable Node detection. Explicit `--node` grants the
full host permissions listed below.

| Capability | `embedding::Host` default (library) | CLI (`run`, `serve`, `compile` executables) |
|---|---|---|
| Module loading | none (`load_module` → `Failed`) | **reads any user-readable file** (relative/absolute/`file:` URL, `node_modules/` packages resolved in Rust), incl. `with { type: "text" }` / `"json"` |
| `process.env` | `[]` | **entire process environment** with `--node` (`StdEnv`) |
| `process.cwd()` | `None` → `"/"` | real working directory with `--node` |
| `process.argv` | `Host::argv` → `[]` (guest sees `["node"]`) | CLI arguments |
| stdout / stderr | `write_stdio` → `false` | streamed to terminal |
| `node:fs` | `EACCES` | **real host filesystem** with `--node` (`StdFs`), with the user's permissions |
| `node:dns` | `ENOTFOUND` | **system resolver** with `--node` (`StdDns`) |
| `fetch`, `node:http` client | rejected | **unfiltered outbound HTTP(S)** with `--node` and `serve` (`HttpFetch`) |
| `node:http` server | in-process dispatch only | `run --node` can bind listeners on any address allowed to the process. `serve` captures one listener per worker on the CLI address. Both default to loopback. |
| `node:net`, `node:tls`, `child_process` | denied | denied (`child_process` always throws `EACCES`) |
| Microtask budget | 100,000 | **unlimited** unless `--microtask-budget N` |
| Disk cache | on | on (see [cache defaults](#4-precompiled-native-code-cwasm-and-filestore-trust-checks)) |

> **CLI warnings:** `offscript run --node` and `offscript compile --node` executables are **not** isolated from the user's files, environment, or network: they can read and write any file the user can, read every environment variable, and make outbound requests (no proxy, manual redirects, no IP filtering, so loopback, RFC 1918, and `169.254.169.254` are reachable). `offscript serve` (`src/http/server.rs`) likewise allows unfiltered outbound HTTP(S). Use the CLI only for code you trust as much as a `node` script; run untrusted code through the library host (§5), and put `serve` behind an egress firewall.

### Outbound HTTPS on Linux

`offscript run --node`, `offscript serve`, their standalone executables and
the library's `HttpFetch` share the [same trust policy](../src/http/outbound.rs).
They check the certificate chain and hostname for HTTPS requests. The client
chooses its trust store on first use. Restart long-running servers after
changing the store.

Linux uses the system CA store when one is present. To restrict trust to
your own roots, set [`SSL_CERT_FILE` or `SSL_CERT_DIR`](https://docs.rs/rustls-native-certs/latest/rustls_native_certs/fn.load_native_certs.html)
before starting Offscript. A nonempty file path names a PEM bundle. A directory
list uses colon separators. Invalid settings can prevent the client from
starting, even for plain HTTP.

Minimal images without a system bundle or populated certificate directory
use [Mozilla roots](https://github.com/rustls/webpki-roots) bundled in the
executable. Explicit certificate settings disable this fallback. Offscript
never adds the bundled roots to an existing store or switches stores after a
failed handshake. Update Offscript and rebuild standalone executables to
refresh the bundled roots, or install a managed CA bundle in the image.

## 2. Host surface (`offscript::embedding::Host`)

Required methods: `offscript()`, `offscript_mut()`, `runtime_charge(&mut self, bytes: usize) -> wasmtime::Result<()>`. Override `compile_native` to isolate codegen in a killable, resource-bounded process. Offscript re-exports its extended Wasmtime as `offscript::wasmtime`; embedders add only `offscript = { git = "https://github.com/jeromegn/offscript" }` (no `[patch.crates-io]` block) and use that re-export.

### ⚠ Allow-by-default hooks (review for untrusted code)

| Hook | Default | Grants | Lockdown |
|---|---|---|---|
| `allow_dynamic(realm, kind: DynamicKind)` | `true` | `eval`/direct eval, `Function`/generator/async ctors, `Script`, `Module`, runtime `import()` (`ModuleLoad`) | `false` or filter by `DynamicKind` (CSP no `unsafe-eval`; blocks guest-triggered Cranelift compiles) |
| `allow_web_assembly(realm)` | `true` | `WebAssembly.Module`/`compile`/`instantiate` from bytes, Wasm memory/table/fn allocation, sharing | `false`, or `JavascriptOptions { web_assembly: Some(false), .. }` |
| `allow_local_fetch(realm, url)` | `true` | `data:` and same-registry `blob:` fetches | usually fine (`allow_cross_realm_blob_fetch` is already `false`) |
| `dynamic_disk_cache()` / `module_cache()` | `true` | writes eval/Function units, tier-up records, module native code in the private runtime cache (SHA-256 of source + config) + process reuse list | `false` for shared/private/ephemeral hosts (`OFFSCRIPT_MODULE_CACHE=0` disables module cache globally) |
| `share_tier_up_history()` | `true` | shares tier-up observations via Store checkpoint history | `false` when principals share a `Store` (prefer 1 `Store`/sandbox) |

### Deny-by-default hooks

| Group | Hooks: default → guest sees |
|---|---|
| Fetch | `start_fetch` → `false`; `stream_fetch_upload` → `false`; `fetch_upload_limit` → `0`; `fetch_snapshot_limit` → `None` (**unbounded**: set `Some(n)`); `allow_fetch_scheme` → `false`; `fetch_base_url` → `None` |
| Process | `env_vars` → `[]`; `cwd` → `None` (`"/"`); `argv` → `[]` (`["node"]`); `write_stdio` → `false` |
| TCP / TLS | `start_tcp_connect` → `false` (`ECONNREFUSED`); `start_tcp_upgrade_tls` → `false` (`ENOTSUP`); `tcp_write` → `false` (`EPIPE`) |
| DNS | `dns_lookup` → `Err(ENOTFOUND)` (literal IPs resolve in guest JS without calling host) |
| FS | `fs_read_file`, `fs_write_file`, `fs_mkdir`, `fs_readdir`, `fs_stat`, `fs_unlink`, `fs_rm`, `fs_rename`, `fs_realpath` → `EACCES` |
| SQLite | `sqlite_open` → `None` (falls back to `fs_read_file`/`fs_write_file`, inheriting deny policy; never touches OS disk) |
| Modules | `load_module` → `Failed("this host loads no modules")`; `precompile_module` → `false` |

FS paths are normalized before reaching the host (`normalize_virtual_path`: absolute POSIX, no NUL, ≤ 4096 bytes, `.`/`..` resolved lexically, clamped at `/`). Symlink handling is the host's job—never follow links out of your jail.

### Opting into the CLI's real I/O

The implementations the CLI uses are public in `offscript::embedding`. A library host can delegate a hook to one, or wrap it to filter first; each grants exactly what the CLI grants for that hook:

| Built-in | Hooks | Exposes | Narrowing |
|---|---|---|---|
| `StdFs` | `fs_*` | the host filesystem with the process's permissions | `StdFs::rooted(jail_dir)` confines paths to one directory; wrap to make it read-only or filter paths |
| `StdDns` | `dns_lookup` | the system resolver | wrap to allow-list names; still re-check resolved IPs at connect time |
| `HttpFetch` | `start_fetch` | unfiltered outbound HTTP(S) | `HttpFetch::with_ip_filter(...)` (filters literal IPs, DNS results and redirects), or wrap `start_fetch` to filter schemes/hosts (§5) |
| `StdEnv` | `env_vars`, `cwd`, `argv` | the process's environment, working directory and arguments | wrap to pass an allow-list of keys |

Granting one never grants another: a host that uses `StdFs::rooted` alone still denies DNS, network, and environment access.

### Compile-time surface reduction

| Knob | Default | Effect |
|---|---|---|
| `JavascriptOptions::node_compat` | `false` | omits `offscript:node`, `Buffer`, `process`, `node:*` |
| `JavascriptOptions::web_assembly` | `None` (Script/Browser on) | `Some(false)` drops WebAssembly JS API |
| `web_fetch`, `web_compression`, `web_timers`, `web_messaging`, … | Script on / Browser off | set `Some(false)` per group |
| `web_crypto`, `web_url`, `web_streams`, `text_codecs`, … | `true` | set `false` |
| `web_linking` (whole-program only) | `WebLinking::Names` | links only globals referenced by the program |
| `regexp_engine`, `normalizer` | `EngineLinking::Auto` | `Never` omits the engine |
| Cargo features | `http jemalloc web-crypto web-compression node-sqlite wasm-owned-continuations` | build with `--no-default-features` and add back only what you need |

## 3. CPU, stack, async, and memory controls

| Control | Configure | Default | Cost / notes |
|---|---|---|---|
| **Epoch interruption** (recommended) | `Config::epoch_interruption(true)`, `Store::set_epoch_deadline(n)`, `Engine::increment_epoch()` | off in `runtime_config()`; `serve`: 10 ms ticks, `--timeout-ms/10` deadline (default 30000 ms, max 1 h) | cheap check at fn entries/loop headers; changes engine compatibility hash (artifacts must match; `serve` enables it) |
| **Fuel** (deterministic) | `Config::consume_fuel(true)`, `Store::set_fuel(n)`, CLI `run --fuel N` | off; REPL 100M/cell (`FUEL_LIMIT`) | counts every Wasm op (noticeable slowdown); changes compat hash (no sharing with fuel-off `.cwasm`/caches); `execute_javascript_module` refuses fuel engines. Use for gas metering/reproducibility |
| **`Host::runtime_charge(bytes)`** | return `Err` to abort | CLI host: always `Ok` | epochs/fuel don't interrupt host calls; charged *before* native work: PBKDF2 (`iterations×64`), scrypt/Argon2 (`memory×passes`), KDF/random output, fetch bytes, FS/TCP I/O, SQLite (64 KiB / 1,024 rows), dynamic compile (`0`). Check wall-clock deadlines here too |
| **Call depth** | `RunOptions::max_call_depth`, `set_max_call_depth`, `run --max-call-depth N` (`0` = off) | 1000 | catchable `RangeError`; keep ≤ `max_wasm_stack / RECOMMENDED_STACK_PER_CALL` (2 MiB / 2 KiB) |
| **Stack** | `WASM_STACK_BYTES` (2 MiB `max_wasm_stack`); run on `GUEST_THREAD_STACK_BYTES` (16 MiB) via `with_guest_stack` / `guest_thread_builder` | — | smaller native stacks (Rust 2 MiB default, Tokio workers) can SIGSEGV; run guests on dedicated threads |
| **Microtask budget** | `RunOptions::microtask_budget`, `set_microtask_budget`, `run --microtask-budget N` (`0` = off) | library 100,000; CLI `run` unlimited | 1 counter/job; aborts `Promise.then` loops with "Microtask budget exceeded" |
| **GC heap size** | `Config::gc_heap_initial_size` | Library and `offscript-http` 8 MiB, `run` 16 MiB, `repl` 4 MiB, `serve` 16 MiB per worker | Pages commit on first use. The heap can grow beyond the initial size. |
| **Hard memory caps** | `Store::limiter(...)` (`StoreLimits`); `configure_gc_heap_policy(store, GcHeapPolicy { max_capacity_bytes: Some(n), .. })` | uncapped | without either, only the OS limits a sandbox; `--gc-target-percent` is a growth heuristic, not a cap |
| **`trim_memory(store, runtime, level)`** | between turns only (errors if re-entrant) | — | `Light`: discards unused GC/linear pages + evicts caches (no GC/guest code). `Full`: adds blocking full GC. `TrimReport.duration_micros` measures cost; doesn't purge allocator |
| **`serve` workers** | `--workers N` (1–256), `--max-requests N`, `--gc-idle-ms N` | 1, 256, 1000 | 1 thread and 1 `Store` per worker. **App globals persist across requests**. A synchronous timeout [restarts the affected Node worker](http-runtime.md#request-failures). |
| **Shared memory blocking** | `set_shared_memory_can_block(store, bool)` | `false` for custom hosts | keep `false` on async/Tokio executors so `Atomics.wait` can't block; `true` only on dedicated worker threads |

### Built-in hard limits (non-configurable)

| Subsystem | Limits (source) |
|---|---|
| RegExp (`crates/regex-engine`) | runs in Wasm (epochs/fuel interrupt catastrophic backtracking); 1 GiB heap + 32 MiB backtrack stack (`OFFSCRIPT_REGEX_MEMORY_LIMIT` / `OFFSCRIPT_REGEX_BACKTRACK_LIMIT`). **No step budget**: epochs/fuel required for CPU DoS |
| `node:zlib` (`zlib_host.rs`) | 64 MiB default output/call, 256 MiB cap, 64 KiB growth steps (zip bombs fail before allocating); 256 live contexts/Store; zstd level ≤ 22, `windowLog` ≤ 27 |
| `CompressionStream` (`web_compression_host.rs`) | 256 live contexts; 64 KiB codec chunks |
| `node:crypto` (`node_crypto.rs`, `crypto_host.rs`) | 4096 handles/Store; 1 MiB secret keys/key docs; 64 MiB KDF/`randomBytes` output; PBKDF2 ≤ 10M iters; scrypt `maxmem` 32 MiB default / 256 MiB cap; Argon2 ≤ 256 MiB, ≤ 1024 passes, parallelism ≤ 64; RSA ≤ 8192 bits |
| WebCrypto keys (`crates/crypto-host/lib.rs`) | 256 MiB live key bytes, 16,384 keys, 64 MiB/key; `Zeroizing` key bytes |
| `node:sqlite` (`sqlite_host.rs`) | custom in-memory VFS, no `xDlOpen`, no URI names; `ENABLE_LOAD_EXTENSION=0`, `TRUSTED_SCHEMA=0`, `LIMIT_ATTACHED=0`, attach create/write off; `DEFENSIVE` on by default (guest may pass `defensive: false`, as in Node); 64 DBs, 512 stmts, 64 MiB/DB & result, `all()` ≤ 1M rows, `LIMIT_LENGTH` 16 MiB, SQL 1 MiB, 2000 cols, expr depth 250; progress handler every 10,000 VM steps aborts at 5,000 ticks (~50M steps/call, halting runaway recursive CTEs) |
| `node:wasi` (`mod_wasi.js`) | preopens map to virtual `fs_*` hooks; `..` escapes → `ENOTCAPABLE`; 1024 fds; 64 MiB/file |
| `node:net`/`fs` I/O (`io_host.rs`) | 1024 TCP sockets/Store, 64 KiB metadata, 4096-byte paths, 64 MiB/FS call, 64 KiB delivery chunks; `retire_tcp_sockets(store, realm)` always calls `tcp_destroy` even on guest trap |
| `serve` diagnostics | `/__offscript/diagnostics/{memory,trim}` need `--memory-details`; `/gc` needs `offscript-http --memory-diagnostics` (both off by default); `offscript-http` enables `/__offscript/metrics` by default (`offscript serve` doesn't). Never expose on public listeners |

## 4. Precompiled native code (`.cwasm`) and `FileStore` trust checks

The cache root defaults to `~/.cache/offscript` on Linux and
`~/Library/Caches/offscript` on macOS. An absolute `XDG_CACHE_HOME` selects
`$XDG_CACHE_HOME/offscript`. Set `OFFSCRIPT_CACHE_DIR` to an absolute path
to override both. Offscript skips disk caching if that override is invalid.

`Module::deserialize*` is `unsafe`. Treat native artifacts as executable code.
`offscript run foo.wasm` validates and compiles an Offscript Wasm GC module.
The release CLI includes trusted native runtime artifacts in the executable.
For native code loaded from the cache or an external runtime directory,
[`runtime_cache.rs`](../src/runtime_cache.rs) and [`precompiled.rs`](../src/precompiled.rs)
apply these checks.

| Check | Private cache (`<cache>/runtimes`) | Distribution (`$OFFSCRIPT_PRECOMPILED_DIR` or `<exe dir>/offscript-runtimes`) |
|---|---|---|
| Open | `O_NOFOLLOW` dir fd, then `openat`/`fstat` | every path component opened `O_NOFOLLOW` from `/` |
| Owner | effective uid | root or effective uid |
| Mode | dir `0700`; regular files `0600`, `nlink == 1` | no group/world write (`mode & 0o022 == 0`), e.g. `0755`/`0644` |
| Names | `runtime-*` / `unit-*`, no `/` | index ≤ 1 MiB, ≤ 128 keys, ≤ 8 candidates, `runtime-package-*.cwasm` |
| Writes | `O_CREAT\|O_EXCL\|O_NOFOLLOW` `0600` temp + atomic `renameat`; mapped inodes never edited | read-only |
| Binding | filenames carry `OFFSCRIPT_RUNTIME_BUILD_ID` + engine `precompile_compatibility_hash` (config, GC, ISA, fuel, epoch); Wasmtime re-checks | same |
| Bounds | 128 runtime files; 512 MiB units (LRU) | — |

Failed checks become cache misses (with a one-line `ignoring unsafe precompiled runtime` warning for distributions). **Operator rules:** never point `OFFSCRIPT_CACHE_DIR` or `OFFSCRIPT_PRECOMPILED_DIR` at shared/world-writable volumes; publish `.cwasm` by atomic rename (never edit mapped files in place); isolate caches per sandbox or disable caching (§2).

## 5. Lockdown recipe

```rust
use offscript::embedding::{self, FetchId, FetchRequest, RealmId};
use std::net::IpAddr;
use offscript::wasmtime::{self, Config, Engine, Store, StoreLimits, StoreLimitsBuilder};

struct Sandbox {
    state: embedding::State, limits: StoreLimits, charged: usize, budget: usize,
    egress: Egress, // resolves DNS, re-checks every IP with `forbidden`, then connects
}

impl embedding::Host for Sandbox {
    fn offscript(&self) -> &embedding::State { &self.state }
    fn offscript_mut(&mut self) -> &mut embedding::State { &mut self.state }
    fn runtime_charge(&mut self, bytes: usize) -> wasmtime::Result<()> {
        self.charged = self.charged.saturating_add(bytes);
        if self.charged > self.budget { wasmtime::bail!("sandbox host-work budget exceeded"); }
        Ok(())
    }
    fn allow_dynamic(&self, _: RealmId, _: offscript::units::DynamicKind) -> bool { false }
    fn allow_web_assembly(&self, _: RealmId) -> bool { false }
    fn dynamic_disk_cache(&self) -> bool { false }
    fn module_cache(&self) -> bool { false }
    fn share_tier_up_history(&self) -> bool { false }
    fn fetch_snapshot_limit(&self, _: RealmId) -> Option<usize> { Some(1 << 20) }
    fn start_fetch(&mut self, _: RealmId, id: FetchId, req: FetchRequest) -> bool {
        let Ok(url) = url::Url::parse(&req.url) else { return false };
        if url.scheme() != "https" { return false; }
        if let Some(Ok(ip)) = url.host_str().map(|h| h.trim_matches(['[', ']']).parse::<IpAddr>()) {
            if forbidden(ip) { return false; }
        }
        self.egress.start(id, req, forbidden) // deliver via embedding::deliver_fetch
    }
}

/// Loopback, RFC 1918, link-local (incl. 169.254.169.254), CGNAT, ULA, unspecified.
fn forbidden(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local() || v4.is_unspecified()
            || v4.is_broadcast() || (v4.octets()[0] == 100 && v4.octets()[1] & 0xc0 == 64),
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unspecified() || (v6.segments()[0] & 0xfe00) == 0xfc00
            || (v6.segments()[0] & 0xffc0) == 0xfe80 || v6.to_ipv4_mapped().is_some_and(|v4| forbidden(IpAddr::V4(v4))),
    }
}

fn sandbox_store(engine: &Engine, egress: Egress) -> Store<Sandbox> {
    let limits = StoreLimitsBuilder::new().memory_size(64 << 20).instances(16).build();
    let mut store = Store::new(engine, Sandbox { state: embedding::State::default(), limits, charged: 0, budget: 256 << 20, egress });
    store.limiter(|t| &mut t.limits);
    offscript::configure_gc_heap_policy(&mut store, offscript::GcHeapPolicy { max_capacity_bytes: Some(64 << 20), ..Default::default() }).unwrap();
    store.set_epoch_deadline(50);
    store
}

fn engine() -> wasmtime::Result<Engine> {
    let mut config: Config = offscript::runtime_config();
    config.epoch_interruption(true).consume_fuel(false).gc_heap_initial_size(2 << 20);
    let engine = Engine::new(&config)?;
    let ticker = engine.clone();
    std::thread::spawn(move || loop { std::thread::sleep(std::time::Duration::from_millis(10)); ticker.increment_epoch(); });
    Ok(engine)
}
// Link via `embedding::link`/`link_page`, run on `guest_thread_builder()` threads, reset `charged`
// & epoch deadline each turn, and call `retire_tcp_sockets`/`retire_fetches` on realm teardown.
```

## Production checklist

1. Isolate sandboxes in separate `Store`s (separate processes per trust domain); never run untrusted code on the CLI host, which has the user's file, environment, and network access.
2. Disable allow-by-default hooks (`allow_dynamic`, `allow_web_assembly`, `dynamic_disk_cache`, `module_cache`, `share_tier_up_history`, or set `OFFSCRIPT_MODULE_CACHE=0`) unless required.
3. Enable epoch interruption with a watchdog thread and per-turn deadlines (fuel only for deterministic metering), and enforce per-turn host-work + wall-clock budgets in `runtime_charge`.
4. Cap memory via `Store::limiter` and `GcHeapPolicy::max_capacity_bytes`; call `trim_memory(Light)` between turns.
5. Keep call depth ≤ 1000, microtask budget set (library default 100,000), and run guests on `GUEST_THREAD_STACK_BYTES` threads.
6. Validate resolved IPs at connect time in `start_fetch`/`start_tcp_connect`/`dns_lookup` (wrap `HttpFetch`/`StdDns` rather than granting them bare); confine `StdFs` with `StdFs::rooted`; set `fetch_upload_limit` and `fetch_snapshot_limit`; firewall `serve` egress.
7. Compile out unused surface (`node_compat: false`, `JavascriptOptions` web groups, Cargo features), keep `--memory-details` off on public listeners, keep cache/precompiled dirs private (`0700`, owner-only) with atomic `.cwasm` renames, and run non-root inside a container/seccomp sandbox.
