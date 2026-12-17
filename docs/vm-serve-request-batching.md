# `vm serve`: requests that are ready together share one VM turn

`offscript vm serve` runs each worker's microVM inline on the worker's own
thread: a pinned `vm-worker-N` thread with its own `SO_REUSEPORT` listener
and a `current_thread` runtime. Before this change every request paid for its
own excursion into the VM: enter, run one handler, exit with one response. Under
load a worker has several keep-alive connections with a request waiting, and
the excursion cost (ring or KVM entry and exit, the bridge's ingress and
egress copies, the response hypercall) is paid once per request.

Now a stateful HTTP worker (the default; not `--stateless-reset`) runs every
request that is ready when its VM becomes free in **one** turn, 1 to 32 of
them, with no added delay:

- A connection task reads the request body, queues the request on its
  worker and waits for the reply on a `oneshot` channel. A worker with only
  one open connection skips the queue and runs the request inline as before:
  an HTTP/1.1 connection never has two requests in flight, so there is
  nothing to batch with.
- The worker's batch runner takes the VM and runs what is queued. One
  request takes the existing single-request path unchanged; two or more go
  into one batch turn.
- Requests gather without any delay. A synchronous VM turn blocks the
  worker thread, so the requests that arrive meanwhile wait in their socket
  buffers; the next I/O poll wakes all of those connections at once, and they
  queue their requests before the runner (woken by the first of them) runs.
  After a turn that batched, the runner also yields once
  (`tokio::task::yield_now()`) before taking the queue: on a `current_thread`
  runtime a yielded task resumes only after the scheduler has polled the I/O
  driver with a zero timeout, which picks up requests that arrived since the
  last poll. No timer or sleep is involved, and a worker whose turns hold one
  request each skips the yield.

`--stateless-reset` keeps one request per turn: it rewinds the VM after each
reply, which would change what a batch's later requests see.

## Protocol

The batch turn reuses `module_host(100)` of the HTTP epilogue
(`VM_HTTP_EPILOGUE` in `src/unikernel_vm.rs`).

**Ingress.** `M`, then for each request a 7-digit decimal length and the
request's usual `L`/`E` text ingress
(`docs/unikernel-http-streaming.md`). A request with a byte body (`B`
framing) cannot join: the batch ends before it, and it runs in a later turn.
A batch also ends before a request that would take the ingress past 64 KiB
(the worker's retained scratch buffer, well inside the 1 MiB Slot 2 window).

**Egress.** One ordinary text response:

```
200
x-offscript-batch	N[+];LEN1,LEN2,...

<egress 1>\n<egress 2>\n...
```

- `N` requests settled within the turn. Their egress texts follow in request
  order, each followed by `\n`. `LEN` is each one's `String.length` (UTF-16
  code units); the host converts it to UTF-8 bytes while splitting (ASCII
  text is checked once and needs no walk).
- `+`: request `N + 1` did not settle in the turn. Its handler returned a
  pending promise (`\0P`) or a byte or streamed body (`\0B` + head). It is
  now the bridge's in-flight request.
- A reply over `CONSOLE_BUF_CAP` leaves the guest as one stream chunk, like
  any large text response; the host collects it the same way.

**Resume.** After sending the settled replies, the host resumes the
in-flight request with ingress `C`. The epilogue answers `C` exactly as
`100` would have answered that request on its own (`poll()` for a pending
promise, or the saved `\0B` head), so the rest of its life (timers, outbound
`fetch()`, byte and streamed bodies, op `103` chunks) is the existing
multi-tick path. The requests after it in the batch never started: they go
back to the head of the worker's queue, in order.

**Capability probe.** A worker sends an empty `M` once before its first
batch. It runs no handler. An older snapshot's epilogue does not know `M`: it
fails its legacy JSON framing before reaching the handler and answers `500`,
and that worker then stays on single turns.

## Semantics

- Requests run in arrival order (queue order) in one VM, exactly as
  consecutive single turns would. A stateful worker already shares state
  across requests, so a handler sees the same state either way. The test
  `vm_http_batch_turns_match_single_turns` checks byte-equal responses for
  sync, timer, `ReadableStream`, Unicode (including a lone surrogate), large
  (6,000 B), throwing, empty and `POST` handlers in one batch.
- A handler that throws answers `500` for its own request; the batch goes on.
- A batch turn the VM fails (crash, OOM, an exit it cannot take) rewinds the
  VM to its template and reruns each request of the batch alone, so each
  request gets the reply its own turn would give, but **effects outside the
  VM may repeat**: an outbound `fetch()` that an earlier request of the
  failed batch made runs again. After such a failure the worker runs single
  turns for at least as many turns as the batch had requests.
- A batch turn that waited on an outbound `fetch()` held up the replies it
  had already settled. The worker then runs single turns for the next 256
  turns.
- The queue holds at most one request per connection (HTTP/1.1 without
  pipelining), so it is bounded by the worker's open connections. A request
  whose client went away is dropped from the queue without running.
- `VM server stopped:` now also prints `batches` (batch turns that did not
  fail) and `batched_requests` (requests those turns ran, including the
  in-flight one each handed over).

## Measurements

The app is the Hono 4.13 + Zod 3.25 + Preact 10.29 storefront of
`docs/unikernel-cpl3-ring.md` (`app.mjs`, unbundled: `vm snapshot --http`
links its ES module graph), served from a `.uksnap` with
`OFFSCRIPT_UNIKERNEL_BACKEND=ring` on the host's loaded `offscript_ring.ko`.
The baseline is the same build with batch turns compiled off (every request
through its own turn, as before). Fresh server per run, baseline and batch
builds interleaved, 2 s warm-up then 5 s timed; medians of 3 runs, which
varied by at most 1.5%. 1 worker: server
on CPU 12, one `http-bench` on CPUs 6–7. 4 workers: server on CPUs 12–15,
three `http-bench` processes on CPUs 6–7, 8–9, 10–11. No errors in any run.

| Workers, route, clients | Before (req/s) | Batch turns (req/s) | Ratio | p50 / p99 before (ms) | p50 / p99 batch (ms) | Requests per VM exit |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1, `GET /fixed`, 1 | 9,810 | 9,759 | 0.99 | 0.10 / 0.14 | 0.10 / 0.14 | 1.0 |
| 1, `GET /fixed`, 2 | 12,293 | 12,008 | 0.98 | 0.16 / 0.20 | 0.16 / 0.21 | 1.0 |
| 1, `GET /fixed`, 4 | 12,550 | 19,209 | 1.53 | 0.31 / 0.36 | 0.24 / 0.30 | 2.5 |
| 1, `GET /fixed`, 32 | 12,535 | 36,356 | 2.90 | 2.55 / 2.64 | 0.85 / 1.47 | 30.6 |
| 1, `POST /json`, 1 | 7,892 | 7,908 | 1.00 | 0.12 / 0.17 | 0.12 / 0.17 | 1.0 |
| 1, `POST /json`, 2 | 9,418 | 9,281 | 0.99 | 0.21 / 0.26 | 0.21 / 0.26 | 1.0 |
| 1, `POST /json`, 32 | 9,592 | 21,802 | 2.27 | 3.42 / 3.94 | 1.45 / 2.62 | 29.7 |
| 1, `GET /ssr`, 2 | 3,740 | 3,717 | 0.99 | 0.51 / 0.99 | 0.52 / 0.99 | 1.0 |
| 1, `GET /ssr`, 32 | 3,768 | 4,559 | 1.21 | 8.38 / 8.92 | 7.75 / 10.65 | 19.6 |
| 4, `GET /fixed`, 128 | 49,965 | 148,820 | 2.98 | 2.63 / 2.92 | 0.81 / 1.57 | 28.9 |
| 4, `POST /json`, 128 | 38,114 | 87,381 | 2.29 | 3.74 / 4.15 | 1.35 / 3.00 | 29.2 |
| 4, `GET /ssr`, 128 | 14,740 | 17,906 | 1.21 | 8.53 / 10.20 | 6.71 / 14.14 | 29.0 |

- Under load the cheap routes nearly triple: one exit now carries about 30
  requests, and VM time per request (`avg_kvm_run`) drops from 54 µs to
  17 µs on `/fixed` and from 237 µs to 207 µs on `/ssr` (1 worker). The host
  userspace server (`docs/unikernel-cpl3-ring.md`, measured on another day)
  did 57k / 241k req/s on `/fixed` at 1 / 4 workers: about 1.6× the batch
  turns, against 4.6–4.8× before.
- `/ssr` gains 21%: its turn is dominated by rendering (about 200 µs).
  Its p99 rises (8.9 → 10.7 ms at 1 worker, 10.2 → 14.1 ms at 4) because a
  request waits for the whole batch it joined before its reply goes out.
- At 2 clients the two requests alternate and rarely meet (27 batch turns in
  83,559 requests): the queue hop costs 1–2%. At 1 client the inline path
  makes the two builds equal.

## Ring and KVM

The same build (`0d396368d`) was measured on both backends, against host
userspace, in the bare-metal v2 rematch of
[`docs/unikernel-cpl3-ring.md`](unikernel-cpl3-ring.md) (Real application:
Hono + Zod + Preact; same layouts, 2 s warm-up with the timed clients).
There both backends serve the same KVM-captured snapshots, bundle and
unbundled `app.mjs`. With batch turns on, one VM exit carried 27–30
requests under load (19 on SSR at 1 worker) on both backends, and the ring
served 1.21–1.23× KVM on `/json` and `/fixed` and 1.37–1.40× on SSR:

| Workers, route | Host userspace (bundle) | Ring | KVM |
| --- | ---: | ---: | ---: |
| 1, `GET /fixed` | 56,903 | 38,324 | 31,697 |
| 1, `POST /json` | 33,810 | 23,316 | 19,135 |
| 1, `GET /ssr` | 5,344 | 4,653 | 3,331 |
| 4, `GET /fixed` | 239,683 | 158,132 | 129,291 |
| 4, `POST /json` | 137,946 | 93,747 | 76,743 |
| 4, `GET /ssr` | 21,211 | 18,538 | 13,212 |

(req/s, medians of 3, from the bundle; the unbundled `app.mjs` is 1–6%
lower.) The rematch's ring `app.mjs` rows are within 0.5–3.3% of the
batch-turn column above, which was measured from a ring-captured `app.mjs`
snapshot. `--stateless-reset`, which
keeps one request per turn, is covered there too: on the ring it currently
pays a full shadow-table refault per request.

## Remaining costs

- **The queue hop.** With two or more connections open, every request goes
  through the queue: one `oneshot` channel, one wake of the runner task and
  one more wake of the connection task, about 2 µs. When requests do not
  meet (2 clients above) that is a 1–2% loss. Measured at 1 client before
  the two guards: an unconditional `yield_now` (one more scheduler pass with
  a zero-timeout `epoll_wait`) cost about 1%, and the hop another 1.5–2%;
  hence the yield only after a turn that batched, and the inline path for a
  lone connection.
- **Copies.** The epilogue builds the batch reply by string concatenation
  (`out += r + "\n"`), one more copy of each response inside the guest. The
  host splits the reply with `Bytes::slice` (no copy) and decodes each part as
  before.
- **A blocked batch.** Requests queued behind a non-settling request wait for
  its first turn to end (not for it to finish). A batch that waited on an
  outbound `fetch()` holds its settled replies until the fetch returns; the
  256-turn backoff bounds how often that happens on a worker whose handlers
  fetch.
