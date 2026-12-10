# Security

Offscript's isolation model, the host surface an embedder controls, the built-in
DoS limits and what they cost, and a lockdown recipe for running untrusted
JavaScript/TypeScript. Every default below comes from the source (paths
given). Related: [node-compat.md](node-compat.md),
[web-platform.md](web-platform.md), [native-typescript.md](native-typescript.md),
[benchmarks.md](benchmarks.md).

## 1. Threat model

### What the engine guarantees

- **Wasm sandbox.** Guest code is compiled to WebAssembly and run by Wasmtime 50
  (a pinned fork). Offscript has no C++ JS JIT. Native code comes only from
  Cranelift compiling validated Wasm. Guest objects live in the type-checked
  Wasm GC heap (`struct`, `array`, `i31ref`). Byte data lives in
  bounds-checked linear memories. Guest memory never holds raw host pointers.
- **Runtime compilation can be removed.** `eval`, `new Function`, `import()`
  and `WebAssembly.compile` are gated by host hooks (§2). The HTTP serving
  engine is built with `Config::enable_compiler(false)` and only maps
  precompiled code (`src/http/prepared.rs`).
- **No ambient authority in the library.** `src/embedding.rs` describes itself
  as "Capability-free runtime services ... No files, networking, shell, or
  credentials are exposed by this adapter."

### Library host vs CLI host (do not confuse them)

| Capability | `embedding::Host` default (library) | `offscript run` (CLI host, `src/host.rs`) |
|---|---|---|
| Module loading | none (`load_module` → `Failed`) | **reads any user-readable file** by relative/absolute path or `file:` URL, including `with { type: "text" }` / `"json"` imports |
| `process.env` | `[]` | **entire process environment** with `--node-compat` |
| `process.cwd()` | `None` → `"/"` | real working directory with `--node-compat` |
| `process.argv` | `Host::argv` → `[]` (guest shows `["node"]`) | from the CLI host |
| stdout/stderr | `write_stdio` → `false` | streamed to the terminal |
| `node:fs`, `net`, `tls`, `dns`, `child_process` | denied | **still denied** (the CLI host doesn't override `fs_*`, TCP or DNS; `child_process` always throws `EACCES`) |
| Microtask budget | 100,000 | **unlimited** unless `--microtask-budget N` |
| Disk cache | on | on (`~/.cache/offscript`) |

> `offscript run --node-compat untrusted.js` is **not** env- or file-isolated:
> the guest can read every environment variable, and any readable file
> through a text/JSON import. Use the CLI host only for trusted code.

`offscript serve` does **unfiltered outbound HTTP(S)**: guest `fetch()` goes
through `reqwest` with no proxy, manual redirects and no address filtering
(`src/http/server.rs`). A guest can reach loopback, RFC 1918 and
`169.254.169.254`. Put it behind an egress firewall.

### What stays the host's job

- OS/container defense in depth: seccomp, namespaces, cgroups, non-root user.
- SSRF and egress policy in `start_fetch`, `start_tcp_connect` and
  `dns_lookup`. Check the **resolved IP at connect time**, because a hostname
  check alone is open to DNS rebinding.
- CPU and memory quotas: epochs or fuel, `runtime_charge`, `ResourceLimiter`
  and `GcHeapPolicy` (§3).
- Side channels: tenants in one process share caches and cores. Use one
  `Store` per tenant at minimum, and a process per trust domain for
  Spectre-class isolation. Install `SharedArrayBuffer`
  (`embedding::enable_shared_memory`) only if tenants need it, because it gives
  them a high-resolution timer.

## 2. Host surface (`offscript::embedding::Host`)

Required methods: `offscript()`, `offscript_mut()`,
`runtime_charge(&mut self, bytes: usize) -> wasmtime::Result<()>`.

### ⚠ Allow-by-default hooks: review these for untrusted code

| Hook | Default | Grants | Lockdown |
|---|---|---|---|
| `allow_dynamic(realm, kind: DynamicKind)` | `true` | `eval`/direct eval, `Function`/generator/async constructors, `Script`, `Module`, runtime `import()` (`ModuleLoad`) | `false`, or filter by `DynamicKind`. This is CSP "no unsafe-eval", and it stops guests from triggering Cranelift compiles |
| `allow_web_assembly(realm)` | `true` | `new WebAssembly.Module`, `WebAssembly.compile`/`instantiate` from bytes, Wasm memory/table/function allocation, Wasm sharing | `false`, or compile out with `JavascriptOptions { web_assembly: Some(false), .. }` |
| `allow_local_fetch(realm, url)` | `true` | `data:` and same-registry `blob:` fetches | usually fine. `allow_cross_realm_blob_fetch` is already `false` |
| `dynamic_disk_cache()` / `module_cache()` | `true` | eval/Function units, tier-up records and module native code written under `$OFFSCRIPT_CACHE_DIR` / `$XDG_CACHE_HOME/offscript` / `~/.cache/offscript`, keyed by SHA-256 of the source and compiler config, plus a process-wide reuse list | `false` for multi-tenant, private or ephemeral hosts. `OFFSCRIPT_MODULE_CACHE=0` disables module caching for every host |
| `share_tier_up_history()` | `true` | tier-up observations shared through the Store's checkpoint history | `false` when principals share a `Store`. Better: one `Store` per tenant |

Also consider overriding `compile_native` to run code generation in a
killable, resource-bounded process. The trait documents that hook for exactly
this purpose.

### Deny-by-default hooks

| Group | Hooks: default → guest sees |
|---|---|
| Fetch | `start_fetch` → `false` (rejected). `stream_fetch_upload` → `false`. `fetch_upload_limit` → `0`. `fetch_snapshot_limit` → `None` (**unbounded**: set `Some(n)`). `allow_fetch_scheme` → `false`. `fetch_base_url` → `None` |
| Process | `env_vars` → `[]`. `cwd` → `None` (`"/"`). `argv` → `[]` (`["node"]`). `write_stdio` → `false` |
| TCP/TLS | `start_tcp_connect` → `false` (`ECONNREFUSED`). `start_tcp_upgrade_tls` → `false` (`ENOTSUP`). `tcp_write` → `false` (`EPIPE`) |
| DNS | `dns_lookup` → `Err(ENOTFOUND)`. Literal IPs resolve in guest JS without calling the host |
| FS | `fs_read_file`, `fs_write_file`, `fs_mkdir`, `fs_readdir`, `fs_stat`, `fs_unlink`, `fs_rm`, `fs_rename`, `fs_realpath` → `EACCES` |
| SQLite | `sqlite_open` → `None`: falls back to `fs_read_file`/`fs_write_file`, so it inherits the deny policy and never touches the OS disk |
| Modules | `load_module` → `Failed("this host loads no modules")`. `precompile_module` → `false` |

FS paths are normalized before the host sees them (`normalize_virtual_path`):
absolute POSIX form, no NUL bytes, at most 4096 bytes, and `.`/`..` resolved
lexically (clamped at `/`). Symlink semantics belong to the host: never follow
a link out of your jail.

### Compile-time surface reduction

| Knob | Default | Effect |
|---|---|---|
| `JavascriptOptions::node_compat` | `false` | no `offscript:node` imports, `Buffer`, `process` or `node:*` |
| `JavascriptOptions::web_assembly` | `None` (Script/Browser on) | `Some(false)` drops the WebAssembly JS API |
| `web_fetch`, `web_compression`, `web_timers`, `web_messaging`, … | Script on / Browser off | set `Some(false)` per group |
| `web_crypto`, `web_url`, `web_streams`, `text_codecs`, … | `true` | set `false` |
| `web_linking` (whole-program only) | `WebLinking::Names` | links only the globals the program names |
| `regexp_engine`, `normalizer` | `EngineLinking::Auto` | `Never` omits the engine |
| Cargo features | `jemalloc web-crypto web-compression node-sqlite wasm-owned-continuations` | build with `--no-default-features` and add back only what you need. `http` is opt-in |

## 3. CPU, stack, async and memory controls

| Control | Configure | Default | Cost / notes |
|---|---|---|---|
| **Epoch interruption** (recommended) | `Config::epoch_interruption(true)`, `Store::set_epoch_deadline(n)`, watchdog `Engine::increment_epoch()` | off in `runtime_config()`. `serve`: 10 ms ticks, deadline `--timeout-ms/10` per dispatch, `--timeout-ms` default 30000 (max 1 h) | a cheap check at function entries and loop headers. Changes the engine compatibility hash, so artifacts must come from an epoch-enabled engine (the `serve` engine is one) |
| **Fuel** (deterministic) | `Config::consume_fuel(true)`, `Store::set_fuel(n)`. CLI `run --fuel N` | off. REPL: 100M per cell (`FUEL_LIMIT`) | counts every Wasm operation, so expect a noticeable slowdown (not measured here). Changes the compatibility hash: fuel-off `.cwasm` and caches can't be shared, and `execute_javascript_module` refuses fuel engines. Use for gas metering or reproducibility |
| **`Host::runtime_charge(bytes)`** | return `Err` to abort | CLI host: always `Ok` | epochs and fuel don't interrupt host calls. Offscript charges *before* expensive native work: PBKDF2 (`iterations×64`), scrypt and Argon2 (memory×passes), KDF/random output size, fetch bytes, FS and TCP I/O, SQLite (64 KiB per 1,024 rows), dynamic compilation (`0`). Also check wall-clock deadlines here |
| **Call depth** | `RunOptions::max_call_depth`, `set_max_call_depth`, `run --max-call-depth N` (`0` = off) | 1000 | catchable `RangeError`. Keep depth ≤ `max_wasm_stack / RECOMMENDED_STACK_PER_CALL` (2 MiB / 2 KiB) |
| **Stack** | `WASM_STACK_BYTES` (2 MiB `max_wasm_stack`). Run guests on threads with `GUEST_THREAD_STACK_BYTES` (16 MiB): `with_guest_stack`, `guest_thread_builder` | | a smaller native stack (Rust's 2 MiB thread default, Tokio workers) can SIGSEGV the process. Run guests on dedicated threads |
| **Microtask budget** | `RunOptions::microtask_budget`, `set_microtask_budget`, `run --microtask-budget N` (`0` = off) | library 100,000; CLI `run` unlimited | one counter per drained job. Ends `Promise.then` loops with "Microtask budget exceeded" |
| **GC heap size** | `Config::gc_heap_initial_size` | library `runtime_config()` 8 MiB. CLI `run` 16 MiB, `repl` 4 MiB, `serve` 2 MiB per worker, `offscript-http` 8 MiB | pages are committed on touch. Per the comments in `src/cli/mod.rs`, 16 MiB instead of 4 MiB means 9–14% fewer instructions on short runs and 2–3% on long ones, for ~4 MiB more resident memory (7 MiB peak) |
| **Hard memory caps** | `Store::limiter(...)` with `StoreLimits`. `configure_gc_heap_policy(store, GcHeapPolicy { max_capacity_bytes: Some(n), .. })` | uncapped | without either, only the OS limits a tenant. `--gc-target-percent` is a growth heuristic, not a cap |
| **`trim_memory(store, runtime, level)`** | between turns only (errors if called re-entrantly) | | `Light`: discards known-unused GC and linear pages and evicts caches, with no GC and no guest code. `Full`: adds a blocking full collection. `TrimReport.duration_micros` gives the measured cost. Doesn't purge the allocator |
| **`serve` workers** | `--workers N` (1–256), `--max-requests N`, `--gc-idle-ms N` | 1, 256, 1000 | one thread and one `Store` per worker. **App globals persist across requests in a worker.** `--max-requests` limits concurrent in-flight requests (a semaphore); it does *not* recycle workers. A trap or timeout returns 500 and the worker keeps the same `Store` |
| **Shared memory blocking** | `set_shared_memory_can_block(store, bool)` | `false` for custom hosts | keep `false` on async/Tokio executor threads so `Atomics.wait` can't block the executor. Set `true` only for dedicated worker threads |

### Built-in hard limits (no configuration)

| Subsystem | Limits (source) |
|---|---|
| RegExp (`crates/regex-engine`) | runs inside Wasm, so epochs and fuel interrupt catastrophic backtracking. 1 GiB heap budget and 32 MiB backtrack stack per engine, overridable with `OFFSCRIPT_REGEX_MEMORY_LIMIT` / `OFFSCRIPT_REGEX_BACKTRACK_LIMIT`. **There is no step budget**: you need epochs or fuel to bound regex CPU |
| `node:zlib` (`zlib_host.rs`) | output per call 64 MiB by default, hard cap 256 MiB, grown in 64 KiB steps, so a zip bomb fails before it allocates. 256 live contexts per Store. zstd level ≤ 22, `windowLog` ≤ 27 |
| `CompressionStream` (`web_compression_host.rs`) | 256 live contexts. 64 KiB codec chunks |
| `node:crypto` (`node_crypto.rs`, `crypto_host.rs`) | 4096 handles per Store. 1 MiB secret keys and key documents. 64 MiB KDF/`randomBytes` output. PBKDF2 ≤ 10M iterations. scrypt `maxmem` 32 MiB default, 256 MiB hard cap. Argon2 ≤ 256 MiB, ≤ 1024 passes, parallelism ≤ 64. RSA ≤ 8192 bits |
| WebCrypto keys (`crates/crypto-host/lib.rs`) | 256 MiB of live key bytes, 16,384 keys, 64 MiB per key. Key bytes are `Zeroizing` |
| `node:sqlite` (`sqlite_host.rs`) | custom in-memory VFS, no `xDlOpen`, no URI names. `ENABLE_LOAD_EXTENSION=0`, `TRUSTED_SCHEMA=0`, `LIMIT_ATTACHED=0`, attach create/write off. `DEFENSIVE` on by default (the guest may pass `defensive: false`, as in Node). 64 databases, 512 statements, 64 MiB per DB and per result, `all()` ≤ 1M rows. `LIMIT_LENGTH` 16 MiB, SQL 1 MiB, 2000 columns, expression depth 250. Progress handler every 10,000 VM steps aborts after 5,000 ticks (~50M steps per call), which halts runaway recursive CTEs |
| `node:wasi` (`mod_wasi.js`) | preopens map onto the virtual `fs_*` hooks. `..` escapes give `ENOTCAPABLE`. 1024 fds. 64 MiB per file |
| `node:net`/`fs` I/O (`io_host.rs`) | 1024 TCP sockets per Store. 64 KiB metadata. 4096-byte paths. 64 MiB per FS call. 64 KiB delivery chunks. `retire_tcp_sockets(store, realm)` always calls `tcp_destroy`, even when guest delivery traps |
| `serve` diagnostics | `/__offscript/diagnostics/{memory,trim}` exist only with `--memory-details`, and `/gc` only with `offscript-http --memory-diagnostics`. Both are off by default. The `offscript-http` binary enables `/__offscript/metrics` by default, but `offscript serve` doesn't. Don't expose diagnostics on public listeners |

## 4. Precompiled native code (`.cwasm`) and the disk cache

`Module::deserialize*` is `unsafe`: crafted or corrupted bytes are arbitrary
native code. Offscript never deserializes `.cwasm` from user input
(`offscript run foo.wasm` validates and compiles through Cranelift). It loads
native code only from stores that pass these checks (`src/runtime_cache.rs`,
`src/precompiled.rs`):

| Check | Private cache (`<cache>/runtimes`) | Distribution (`$OFFSCRIPT_PRECOMPILED_DIR` or `<exe dir>/offscript-runtimes`) |
|---|---|---|
| Open | `O_NOFOLLOW` directory fd, then `openat`/`fstat` on that fd | every path component opened `O_NOFOLLOW` from `/` |
| Owner | effective uid | root or effective uid |
| Mode | directory exactly `0700`. Files regular, `0600`, `nlink == 1` | no group/world write (`mode & 0o022 == 0`), e.g. `0755`/`0644` |
| Names | `runtime-*` / `unit-*`, no `/` | index ≤ 1 MiB, ≤ 128 keys, ≤ 8 candidates, `runtime-package-*.cwasm` |
| Writes | temp file `O_CREAT\|O_EXCL\|O_NOFOLLOW` 0600, then atomic `renameat`. Mapped inodes are never modified | read-only |
| Binding | file names carry `OFFSCRIPT_RUNTIME_BUILD_ID` and the engine `precompile_compatibility_hash` (config, collector, ISA, fuel and epoch). Wasmtime re-checks on load | same |
| Bounds | 128 runtime files. 512 MiB of units, evicted LRU | — |

Any failed check is a cache miss, with a one-line `ignoring unsafe precompiled
runtime` warning for distributions.

**Operator rules:** never point `OFFSCRIPT_CACHE_DIR` or
`OFFSCRIPT_PRECOMPILED_DIR` at shared or world-writable volumes. Publish
`.cwasm` files by atomic rename, never edit them in place while a process
has them mapped. Give each tenant its own cache, or turn caching off (§2).

## 5. Lockdown recipe

```rust
use offscript::embedding::{self, FetchId, FetchRequest, RealmId};
use std::net::IpAddr;
use wasmtime::{Config, Engine, Store, StoreLimits, StoreLimitsBuilder};

struct Tenant {
    state: embedding::State,
    limits: StoreLimits,
    charged: usize,   // host-work budget for this turn
    budget: usize,
    egress: Egress,   // your transport: resolves, re-checks the IP, connects
}

impl embedding::Host for Tenant {
    fn offscript(&self) -> &embedding::State { &self.state }
    fn offscript_mut(&mut self) -> &mut embedding::State { &mut self.state }

    fn runtime_charge(&mut self, bytes: usize) -> wasmtime::Result<()> {
        self.charged = self.charged.saturating_add(bytes);
        if self.charged > self.budget { wasmtime::bail!("tenant host-work budget exceeded"); }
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
        // Literal IPs are rejected here. Hostnames must be re-checked with
        // `forbidden` on every resolved address before connecting (DNS rebinding).
        if let Some(Ok(ip)) = url.host_str().map(|h| h.trim_matches(['[', ']']).parse::<IpAddr>()) {
            if forbidden(ip) { return false; }
        }
        self.egress.start(id, req, forbidden) // deliver replies with embedding::deliver_fetch
    }
}

/// Loopback, RFC 1918, link-local (incl. 169.254.169.254), CGNAT, ULA, unspecified.
fn forbidden(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local()
            || v4.is_unspecified() || v4.is_broadcast()
            || (v4.octets()[0] == 100 && v4.octets()[1] & 0xc0 == 64),
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unspecified()
            || (v6.segments()[0] & 0xfe00) == 0xfc00 || (v6.segments()[0] & 0xffc0) == 0xfe80
            || v6.to_ipv4_mapped().is_some_and(|v4| forbidden(IpAddr::V4(v4))),
    }
}

fn tenant_store(engine: &Engine, egress: Egress) -> Store<Tenant> {
    let limits = StoreLimitsBuilder::new().memory_size(64 << 20).instances(16).build();
    let mut store = Store::new(engine, Tenant {
        state: embedding::State::default(), limits, charged: 0, budget: 256 << 20, egress,
    });
    store.limiter(|t| &mut t.limits);
    offscript::configure_gc_heap_policy(&mut store, offscript::GcHeapPolicy {
        max_capacity_bytes: Some(64 << 20), ..Default::default()
    }).unwrap();
    store.set_epoch_deadline(50); // 50 ticks of the watchdog below
    store
}

fn engine() -> wasmtime::Result<Engine> {
    let mut config: Config = offscript::runtime_config();
    config.epoch_interruption(true).consume_fuel(false).gc_heap_initial_size(2 << 20);
    let engine = Engine::new(&config)?;
    let ticker = engine.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(10));
        ticker.increment_epoch();
    });
    Ok(engine)
}
// Link with `embedding::link`/`link_page`, instantiate, and run turns on
// `offscript::guest_thread_builder()` threads. Reset `charged` and the epoch
// deadline every turn, and call `retire_tcp_sockets`/`retire_fetches` when a
// realm is torn down.
```

## Production checklist

1. Run each tenant in its own `Store` (and a separate process per trust domain). Don't use the CLI host for untrusted code.
2. Make `allow_dynamic` and `allow_web_assembly` return `false` unless a tenant needs them.
3. Make `dynamic_disk_cache`, `module_cache` and `share_tier_up_history` return `false`, or set `OFFSCRIPT_MODULE_CACHE=0`.
4. Turn on epoch interruption with a watchdog thread and per-turn deadlines. Use fuel only for deterministic metering.
5. Implement `runtime_charge` with a per-turn budget and a wall-clock check.
6. Cap memory with `Store::limiter` and `GcHeapPolicy::max_capacity_bytes`. Between turns, use `trim_memory(Light)`.
7. Keep the call-depth limit at 1000 or below and the microtask budget set (the library default is 100,000). Run guests on `GUEST_THREAD_STACK_BYTES` threads.
8. Enforce egress at connect time: reject loopback, private, link-local and metadata IPs in `start_fetch`/`start_tcp_connect`/`dns_lookup`. Set `fetch_upload_limit` and `fetch_snapshot_limit`. Don't put `serve` on an unfiltered network.
9. Compile out what you don't use: keep `node_compat: false`, turn off unneeded `JavascriptOptions` web groups and Cargo features, and leave `--memory-details` off on public listeners.
10. Keep cache and precompiled directories private (`0700`, owner-only), publish `.cwasm` by atomic rename, and run on a non-root user inside a container or seccomp sandbox.
