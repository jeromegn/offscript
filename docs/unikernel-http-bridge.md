# MicroVM HTTP Bridge: Lazy `Request`, Synchronous `Response`, and the `0-VMEXIT` SPSC Ring

`offscript vm serve` runs each request through two layers: the JS bridge that
turns Slot 2 ingress bytes into a `Request` and the handler's `Response` into
Slot 3 egress bytes (`src/unikernel_vm.rs`, `VM_HTTP_EPILOGUE`), and the VMM
protocol that moves those bytes between host and guest
(`crates/unikernel-vmm/src/snapshot/spsc.rs`, `crates/unikernel/src/main.rs`).
This document describes both and records their measured effect.

## 1. Bridge wire format (no JSON on the hot path)

Ingress (host → guest, Slot 2 `SLOT2_INGRESS_GPA`):

```
L|E  METHOD \t URL \n
     name \t value \n        (0..n, in hyper's header order)
     \n
     body bytes
```

- `L` means the host checked that `URL` is already its own WHATWG
  serialization (lowercase ASCII domain or canonical dotted-quad IPv4,
  canonical non-default port, no dot segments, only bytes the path/query
  states keep verbatim) and that `new Request` keeps `METHOD` byte-for-byte.
  `E` disables the lazy path for that request; the check is conservative and
  only ever costs the fast path.
- Header names never contain a tab and hyper rejects CR/LF in targets and
  values, so the first tab on a line is the separator and a value may contain
  tabs.
- A payload starting with `{` is the legacy JSON framing
  (`{"m":..,"u":..,"h":[[k,v]..]}\nBODY`), still accepted for
  `offscript vm run app.uksnap --request PAYLOAD`.

Egress (guest → host, Slot 3 `OutputPage::console`):

```
STATUS \n
name \t value \n             (Headers iteration order: sorted, combined)
\n
body
```

The host decodes headers with one pass over the string and slices the body
out of the owned buffer without copying (`Bytes::from(String).slice(..)`).

## 2. Lazy `VmRequest`

When a request arrives with `L` framing, the handler receives a `VmRequest`:
a class with private fields whose prototype chains to `Request.prototype`.

| Member | Cost |
| --- | --- |
| `method`, `url` | O(1): slices of the ingress string, no URL parse |
| `headers` | first access builds one `Headers` from the header block; cached, so `req.headers === req.headers` |
| everything else (`body`, `bodyUsed`, `text()`, `json()`, `clone()`, `signal`, `cache`, …) | materializes one real `Request` (same arguments the eager path passes) and delegates |

Observable behavior matches a real `Request` for these: `instanceof Request`,
`Object.prototype.toString` (`[object Request]`), `Object.keys` (none),
`JSON.stringify` (`{}`), `req.constructor === Request`, property enumeration.

A `VmRequest` has no `Request` internal slot, so a brand check on it would
fail (`new Request(req)`, `fetch(req)`, `Request.prototype.x.call(req)`).
The host therefore enables lazy requests only when an `oxc` scan of the
handler source (`lazy_request_safe`) finds no way to reach one: no
`Request` reference except as an `instanceof` operand, no `fetch`, and none of
`eval`, `Function`, `Reflect`, `globalThis`/`self`/`window`/`global`,
`structuredClone`, `require`, `import`, `with`, or `.constructor`. Otherwise
every request is a real `Request`, built as before. Non-canonical URLs (`E`)
and legacy JSON payloads also always get a real `Request`, so invalid URLs
still raise at the same point.

## 3. Synchronous `Response` extraction

`Response.json(...)`, `new Response(string | buffer, ...)` and other settled
bodies resolve `res.text()` immediately. The bridge reads that promise with
`__es.promise_state` / `__es.promise_result` instead of attaching `.then`
callbacks and draining. An `async` handler that returns without awaiting is
read the same way.

Each request still runs exactly one `__fsDrain()` checkpoint (previously one
or two), placed where the old bridge ran it: after the handler for promise
results, after the body read for direct `Response` results. Microtasks,
`queueMicrotask`, timers and rejection reports scheduled by a request
therefore still run within that request (covered by the `/micro` case of
`vm_http_lazy_request_bridge_matches_eager_request_semantics`). Pending or
rejected promises (`await` before returning, `ReadableStream` bodies,
rejections) take the previous `.then` + drain path, so their rejections are
always observed.

## 4. `$init` warm-up

The epilogue constructs and discards a `Request`, `URL`, `Headers`,
`Response.json`, string `Response`, and a lazy `VmRequest` during `$init`, so
the `L1` template already contains the runtime's lazily initialized Fetch/URL
state. Requests after a stateless reset (and the first request of every
restored VM) no longer re-run that initialization.

## 5. Adaptive `0-VMEXIT` SPSC request ring

Stateful `vm serve` workers (`--spsc-spin-us`, default 100 µs; `0` restores
the 1-`VMEXIT`/request protocol) run the ring with no new memslots or page
tables:

- **Host → guest:** the producer copies the payload into Slot 2, writes
  `ControlPage::ingress_len`, then publishes `ControlPage::request_id`
  (SeqCst). Slot 2 stays `KVM_MEM_READONLY` to the guest, so a guest cannot
  corrupt host-owned ring state.
- **Guest → host:** after writing the response bytes the guest stores
  `OutputPage::spsc.resp_len` and Release-stores `resp_seq = request_id`
  into the cache-line-aligned `SpscMailbox` at the end of the Slot 3
  `OutputPage` (`CONSOLE_BUF_CAP` shrank by 64 bytes to make room).
- **Spin window:** with `FLAG_SPSC_RING` set, the guest `pause`-spins on
  `request_id` for up to `spsc_spin_us` instead of exiting. The window
  adapts between ¼× and 1× of the maximum: it doubles after a hit and halves
  after each park. A request posted inside the window is served with
  **0 VMEXITs and 0 `KVM_RUN` ioctls**. When the window expires the guest
  parks with one `HC_HTTP_RESPONSE` exit and the pinned vCPU thread sleeps
  (`std::thread::park`, 0% CPU) until the next post (Dekker handshake on
  `SpscLink::state`).
- **Threads:** `WarmVm::serve_spsc` runs the vCPU on the calling (pinned)
  worker thread and the producer on a scoped thread, so the ring cannot
  outlive the VM. The `vm serve` producer resets its affinity to every allowed
  CPU except the vCPU's core; with fewer than two allowed CPUs workers use the
  classic protocol.
- **One request in flight** keeps every shared-memory write single-owner: the
  producer writes Slot 2 only while the guest is idle, and reads the response
  only after `resp_seq` matches. Console overflow (`HC_CONSOLE_FLUSH`, >4 KiB
  responses) and host capability calls are handled by the vCPU thread as
  before.
- **Faults:** a guest panic or unexpected exit fails the in-flight request,
  the worker resets the VM to its `L1` template (`on_fault`), and the ring
  re-arms.
- **`--stateless-reset`** keeps 1 `VMEXIT`/request, because the delta reset
  needs the vCPU paused on the host between requests.

### Cross-tenant hygiene

`WarmVm::reset_spsc_ring` zeroes the previous Slot 2 ingress bytes, rewinds
`request_id`/`ingress_len` and the host sequence, disarms `FLAG_SPSC_RING`,
clears `spsc_spin_us`, and clears the `SpscMailbox`. It runs in
`reset_to_template`, `reset_and_reclaim_idle`, `hot_swap_fixed`, and
`hot_swap_layered_on_l0`. The mailbox is read before it is written, so
already-clean idle-reclaimed pages are not CoW-dirtied.
`kvm_spsc_ring_zero_vmexit_burst_fault_recovery_and_cross_tenant_hygiene`
(`crates/unikernel-vmm`) asserts the zeroed state after each path, including
a 9,000-byte ingress payload.

## 6. Measurements

Host: 32 logical CPUs, Linux KVM, `OFFSCRIPT_AGENT_TEST_OPTIMIZED=1`, other
agents' builds running concurrently (numbers are from repeated runs; `e2e`
percentiles vary by ~±30% between runs).

### Per-request VM time (`vm_http_bridge_and_spsc_ring_benchmark`)

`KVM_RUN` µs per request for the classic and stateless modes; producer-observed
post → response µs for SPSC (3,000 back-to-back requests).

| App | Before: classic / stateless | After: classic / stateless | After: **SPSC** p50 / p99 | SPSC req/s per VM | SPSC exits/req |
| --- | --- | --- | --- | --- | --- |
| raw `module_host` map lookup | 37 / 43 | 37 / 45 | **2 / 6** | 411,749 | 0.0003 |
| `serve(req => Response.json({path: new URL(req.url).pathname}))` | 81 / 695 | 63–66 / 92–94 | **8 / 20** | 107,050 | 0.0003 |
| `serve(async req => new Response(..., {headers}))` | 83 / 695 | 64–67 / 82–86 | **9 / 44** | 95,912 | 0.0003 |
| `serve(req => Response.json({m: req.method}))` | — | 58 / 81 | **6 / 11** | 142,841 | 0.0003 |

"Before" is the same tree with the previous JSON bridge (JSON meta line, eager
`new Request`, `JSON.stringify` headers, `.then` + two drains). Stateless mode
improved because the old bridge re-ran the runtime's Fetch initialization on
every reset (~315 dirty pages per request); now 51–62 pages are dirtied.

`$init` warm-up A/B (`serve-json-url` vs `+no-warmup`): `L1` grows by 17 pages
(431 → 448, +68 KiB of shared template), stateless p50 drops 114–121 → 92–94 µs,
the first request after restore drops 886–1,160 → 726–829 µs, and stateless dirty
pages drop 76 → 62.

### Loopback HTTP (`vm_serve_spsc_ring_burst_http_benchmark`)

2 pinned workers, 8 concurrent keep-alive clients × 250 requests:

| App | Mode | req/s | e2e p50 / p99 µs | VM service µs | exits/req (burst) |
| --- | --- | --- | --- | --- | --- |
| `Response.json` | **SPSC** | **115,898–133,180** | **52–60 / 129–183** | **10.1–10.3** | **0.0000** |
| `Response.json` | classic | 24,905–26,705 | 214–319 / 416–628 | 67.4–70.5 | 1.0 |
| `Response.json` | `--stateless-reset` | 16,466–16,622 | 367–484 / 516–845 | 98.3–100.3 | 1.0 |
| raw `module_host` | **SPSC** | **93,106–155,489** | **48–83 / 79–135** | **2.1–2.7** | **0.0000** |
| raw `module_host` | classic | 38,659–45,697 | 128–173 / 198–380 | 38.5–41.7 | 1.0 |
| raw `module_host` | `--stateless-reset` | 29,281–32,302 | 226–260 / 285–517 | 46.6–48.7 | 1.0 |

Counting the warm-up requests and the final park after the burst, total
exits/request is 0.0089–0.0099 in SPSC mode. With sparse traffic (4 workers,
8 sequential clients, round-robin), 89–264 of 408 requests found their worker
already parked: the ring degrades to the classic 1 exit/request, never more.

### Deferred Slot 3 dirty log (classic `serve_request`)

`WarmVm::serve_request` no longer calls `KVM_GET_DIRTY_LOG` after each turn.
That fetch cleared KVM's bitmap and write-protected every page the turn had
dirtied, so the next turn took a stage-2 write fault on each of them again
(28–41 pages/turn here). KVM's bitmap now accumulates across stateful turns and
is read once by `reset_to_template`, `reset_and_reclaim_idle`, or
`hot_swap_*`. `RequestReport::dirty_slot3_pages` is `0` on `serve_request`.
Callers that need the count use `serve_request_measuring_dirty`, or call
`drain_dirty_slot3_pages` after a run of turns. The one-shot
`offscript vm run --request ... --vm-stats` path uses
`serve_request_measuring_dirty`. Every Slot 3 fetch (including
`run_to_l1_checkpoint`/`run_until_suspend_or_done` pre-clears and
`capture_delta_layer`) ORs into `pending_dirty_bitmap`, so no dirtied page is
lost before the next reset. Before this change, a VM that kept serving after an
`L2` capture missed those pages on its next reset.

`KVM_RUN` µs, 300 back-to-back classic turns on one VM. "Before" values come from
the previous tree, built and run interleaved with "after" under the same host load
(3 runs each). "Per-turn fetch" is the previous protocol run in the same process
as "after" (`serve_request_measuring_dirty`), 3 runs:

| App | Before p50 | Per-turn fetch p50 | **After p50** |
| --- | --- | --- | --- |
| raw `module_host` map lookup | 38–43 | 40–54 | **9–11** |
| `serve(req => Response.json({m: req.method}))` | 60–68 | 62–64 | **20–22** |
| same, legacy JSON ingress | 73–83 | 78–103 | **30–39** |
| `serve(req => Response.json({path: new URL(req.url).pathname}))` | 64–72 | 67–70 | **25–26** |
| `serve(async req => new Response(..., {headers}))` | 66–76 | 69–72 | **26–31** |

Loopback HTTP classic mode (`vm_serve_spsc_ring_burst_http_benchmark`,
2 workers, 8 × 250 requests), before → after over 3 runs each:

| App | req/s | e2e p50 µs | VM service µs |
| --- | --- | --- | --- |
| `Response.json` | 18,098–24,601 → **53,524–55,403** | 272–417 → **137–148** | 71.9–98.1 → **31.7–33.4** |
| raw `module_host` | 31,051–40,444 → **83,724–119,173** | 177–243 → **64–74** | 41.5–52.4 → **11.4–11.5** |

`density_bench 1000 10 4` (1,000 live VMs, 10 worker processes, 4 tenants; run
through `agent-cargo.sh`, so `test262` profile, not `--release`). Warm turns 2–4
`KVM_RUN` p50: 63 / 67 / 67 → **26 / 19 µs**. Warm throughput: 115,296 /
104,771 / 104,384 → **344,669 / 436,745 req/s**. Turn-1 latency (CoW faults),
post-request PSS (218 MiB), reclaim, and hot-swap times did not change beyond
run-to-run noise.

The work per turn in `--stateless-reset` mode does not change: the one fetch per
turn moves from `serve_request` into `reset_to_template`. The reported reset time
therefore rises by about 9 µs (12 → 21 µs for `Response.json`), and that time was
previously unreported. Stateless req/s was 11,095–15,396 before and
11,462–13,179 after, which overlaps within run-to-run noise.

`kvm_stage2_hugepages_slot0_and_cow_pss_invariant` (`crates/unikernel-vmm`)
checks the multi-turn case. After one measured turn, it runs 11 stateful
`serve_request` turns that report 0 pages, then `reset_to_template`. The reset
restored 318 pages, Slot 3 then matched the template byte for byte, and the next
turn saw clean state. Turn 1 took 876–976 µs and turns 2–12 took 23–26 µs (p50).

### Guest ELF

`target/x86_64-unknown-none/test262/offscript-unikernel` RX `PT_LOAD`
`0x1f0ec7` (2,035,399 B) before → `0x1f3107` (2,044,167 B, +8,768 B for the
spin loop and the bulk string crossings) after, 52,985 B below the 2 MiB
hugepage; 0 relocations before and after.

The guest bridge (`crates/unikernel-host`, `JsRequestBridge`) also crosses
ASCII request strings into the runtime with one `fs_string_from_ascii_bytes`
allocation and reads responses back with one `fs_string_flat` range borrow,
instead of one Wasm call per UTF-16 unit (static-literal and non-ASCII strings
keep the per-unit path).

## 7. Remaining costs and recommendations

- **Classic-path floor.** With the deferred dirty log (§6), the raw app
  costs 9–11 µs/request in the classic protocol (down from 37–43 µs) versus
  2–3 µs over the ring. The rest of that gap is the `KVM_RUN` round trip
  itself. `--stateless-reset` still pays one `KVM_GET_DIRTY_LOG` and the
  write-protection faults on each turn, because the reset needs the dirtied
  page set.
- **Producer polling.** The producer waits for `resp_seq` by spinning
  (4,096 `pause`s), then yielding (2,048×), then sleeping 50 µs. Handlers
  slower than ~2 ms see up to 50 µs of added latency, and the producer core
  spins while a request is in flight. A guest-side notification for slow
  requests (one exit only after a time threshold) would remove both.
- **Guest spin cost.** After each response the vCPU core spins up to
  `spsc_spin_us` (25–100 µs adaptive) before parking; at sustained low rates
  that is up to one core-fraction per worker. `--spsc-spin-us 0` disables it.
- **`VmRequest` brand checks.** Code that could forward or brand-check the
  request gets eager real `Request`s (§2); serving such handlers costs the
  previous ~15–20 µs per request.
- **Per-request allocations.** Each response allocates its `String` once (the
  producer copies the console bytes) and the hyper response builder; ingress
  is built in one presized `Vec`.
