# Moving a WAL volume between hosts

This prototype moves **disk ownership** between independent stores.
Each host has its own local WAL, object directory, caches and worker pool.
The move does not transfer VM memory, install an app, or change ingress.
Load the same package and environment on the target and route traffic
there after the command succeeds. The next request starts a new VM.

Use disposable stores in one trusted administrative domain. A gateway
exposes the host's held SSTs, including any data from other tenants in
the same physical file. The local socket checks the connecting UID.
The tunnel must authenticate both hosts and protect the traffic. There
is no public listener, credential exchange or per-tenant authorization
in this protocol. Do not give tenant code access to the socket.

## Set up two stores

Build with `unikernel-local-wal` following the
[local WAL instructions](unikernel-local-wal.md). Create the volume
only at A. Use a private directory for the socket on each host. The
gateway runs independently of `vm deploy`, including while a volume is
idle. Run this on each host with its own state directory.

```sh
bin=target/test262/offscript
mkdir -p "$state"
install -d -m 700 "$XDG_RUNTIME_DIR/offscript"
"$bin" vm volume gateway --local-wal --state-dir "$state" \
    --socket "$XDG_RUNTIME_DIR/offscript/bucket.sock"
```

Keep the gateways running. Each prints the durable 32-digit hexadecimal
ID of its own bucket. Forward B's socket to
`$A/.local-wal/peers/$B_ID.sock` on A and A's socket to
`$B/.local-wal/peers/$A_ID.sock` on B, for example with private SSH
Unix socket forwarding. The local endpoint must belong to the deploy
user. Use short socket paths. For deep state directories, symlink the
ID entry to a shorter tunnel socket. Changing the tunnel does not edit
volume metadata.

From A, where `A` is its state directory, run

```sh
"$bin" vm volume move vaultwarden --local-wal --name data \
    --state-dir "$A" --to-peer "$B_ID"
```

For a return, issue the corresponding command from B targeting A. Use
`--to-peer` for onward moves of volumes with remote references. The
[local command](unikernel-local-wal-move.md) with `--to-state-dir`
still assumes access to the original filesystem. Use matching binaries
for gateway moves. The new message and origin-relative file references
require a peer-aware reader.

### Simulate a link on one host

Run two gateways with separate state directories and separate private
socket paths. Run each of these commands in a separate terminal, using
the IDs printed by the gateways. The test link binds a private socket
and refuses to overwrite a previous one.

```sh
python3 scripts/volume-peer-link.py --rtt-ms 40 \
    --listen "$A/.local-wal/peers/$B_ID.sock" --gateway "$B_SOCKET"
python3 scripts/volume-peer-link.py --rtt-ms 40 \
    --listen "$B/.local-wal/peers/$A_ID.sock" --gateway "$A_SOCKET"
```

The link adds half the requested round-trip time per flight, once for
each request and reply, regardless of payload size. It logs the number
of holds checked, and the byte count, success flag and offset of each
range read. It models established links. It omits bandwidth limits,
packet loss, tunnel setup, encryption and cloud object-store overhead.

## What crosses the link

* The coordinator runs at the source. The destination identifies its
  bucket and reserves the logical volume. The source checks that ID
  before stopping the app. Both deploys retain their exclusive locks.
* A sends the clipped manifests, original bucket IDs, immutable SST
  names and lengths, and optionally up to 32 pages of recent changes.
  Paths and intermediate routing addresses stay local. The destination
  resolves home files and verified local replicas first. For other
  files it checks all required names and sizes in a single request per
  origin, with the origins checked in parallel.
* The [ownership protocol](unikernel-local-wal-move.md#coordination)
  still has three durable decisions. B prepares, A fences itself, B
  activates. The command costs three link round trips plus a round trip
  if B must check remote holds. The initial exchange precedes worker
  drain. Each guest flush still waits for its own local WAL.
* When C takes a volume from B, C must reach A directly for any missing
  files that originated there. B can then go away if it never became an
  origin. An unreachable origin prevents preparation. A later outage
  can still fail a cold read. A missing SST is never interpreted as a hole.
* Each cell permits 16 concurrent foreground requests to remote files.
  A gateway accepts up to 32 simultaneous sessions. A full copy streams
  separately, with at most two promotions per receiving cell. The gateway
  only opens regular files from its own `objects/held` directory. It
  checks the bucket ID, filename, expected length and range bounds.

### Cold reads and memory

The SlateDB mmap cache still serves block hits. On a remote miss of at
most 8 KiB, fetch a 128 KiB aligned window with an 8 KiB overlap for
blocks crossing a boundary. Clip at EOF. All volumes share a 16-entry
LRU keyed by origin, immutable object name, length and offset. Concurrent
fills of one resident entry share a request. A failed fill is retryable.
Larger requests stream in chunks of at most 256 KiB.

Windows normally live in unnamed temporary files on the destination
volume's filesystem. File creation, writes and positional reads run on
the blocking pool. A short result owns just its requested bytes. Where
`O_TMPFILE` or cache writes fail, the same bounded entries use memory.
The 16 entries retain up to 2.125 MiB per cell, plus in-flight reads,
buffers and entries still in use after eviction. Nothing is allocated
per provisioned volume. Window contents are disposable on restart.
The existing promotion policy still counts distinct requested ranges.
A completed replica is length- and checksum-verified, synced and renamed
before local use. There is no automatic drain of origin buckets.

## Recovery

If a move fails or the reply is lost, **retry the identical command
from A**. Never unlock a writer by copying or rolling back a state
directory. To inject a single disconnect, start the A-to-B link with
`--cut-after prepared`, `--cut-after fenced` or `--cut-after active`.
The link drops that message once and accepts the retry.

| Last action before disconnect | A | B | Retry |
|---|---|---|---|
| B prepared | serves | 503 | Re-export, including later writes |
| A fenced | 503 | 503 | Finish the same attempt |
| B activated | 503 | serves | Confirm the existing decision |

The two WALs must survive. There is no automatic failover for a lost
host, network partition or restored copy of an earlier writer. Keep
the original gateways, held files and bucket identities available.
This experiment does not implement a production ownership service or
a replicated object store.

## Measurements on 2026-12-12

Two KVM deploys, two independent local WAL stores and two gateway
processes ran on one shared Linux host with XFS on NVMe. Both
directions used the test link. There were no builds from this experiment
during timing runs. This is a latency simulation on one machine.
No real WAN or separate physical host was measured.

Repeat the [Vaultwarden workload](unikernel-local-wal-move.md#original-checkpoint-path)
with `--to-peer`. At each latency, start fresh, create one account and
attachment at A, move to B, retry, create a second account at B, return
to A, then perform six more alternating moves. Run the four latencies in
ascending and descending order. The two first moves and 12 warm moves
per latency give the following medians in milliseconds. The two columns
for each case separate command time from the immediate application
request. The paired total includes just the two timings for each move.

| Simulated RTT | First move | Cold /alive | First paired total | Warm move | Warm /alive | Warm paired total |
|---:|---:|---:|---:|---:|---:|---:|
| 0 | 161 | 261 | 422 | 62 | 89 | 154 |
| 10 | 189 | 384 | 574 | 101 | 84 | 190 |
| 40 | 308 | 599 | 908 | 213 | 91 | 314 |
| 80 | 484 | 910 | 1,394 | 367 | 96 | 457 |

All 64 moves passed the former-owner HTTP 503 check. Both accounts
were verified once the second existed, including login, cipher decryption
and attachment contents. Cold start includes first-use static asset
extraction. The 0 ms row still uses the gateways and the link processes.
Command time includes CLI startup and admission while A can still serve.
These totals do not measure routing delay or the exact interval of
unavailability.

During the timed warm moves a separate tenant on each deploy completed
a 100-byte POST with `fd_sync` and checked the subsequent GET in a loop.
Pooled p99 for these pairs was 7.89, 6.69, 6.51 and 6.68 ms respectively.
The corresponding no-move control windows measured 7.38, 6.64, 6.51 and
6.69 ms. Every neighbor completed at least nine pairs per move window.
The counts range from 252 to 1,360 pairs per latency. This is evidence
of continued service under this load, without a worst-case guarantee.

### Read-ahead trade-off

Separate single-run experiments at 40 ms RTT compared the first cold
`/alive` on a fresh destination. Data is the sum of gateway response
bodies through that request, before verifying the accounts.

| Fetch policy | GETs | Bytes | Cold request |
|---|---:|---:|---:|
| Exact ranges | 41 | 222,268 | 1,995 ms |
| 64 KiB stride, 8 KiB overlap | 12 | 866,748 | 777 ms |
| 128 KiB stride, 8 KiB overlap | 8 | 1,030,516 | 583 ms |

This workload has clustered small reads. Larger read-ahead cost 4.6
times as many bytes as exact ranges in exchange for 33 fewer requests.
At 80 ms the corresponding times were 3,567, 1,477 and 972 ms. Sparse
workloads and metered inter-region traffic could favor smaller reads.

The optimized executable with the WAL feature grew by approximately
383 KiB. A spot check during the second 80 ms run found 5 and 11 unnamed
window files at the two deploys, totaling 696,320 and 1,466,297 bytes
respectively. The two separate gateways used around 3.8 MiB of anonymous
memory each (about 7 MiB PSS). This is a single sample, not a peak bound.

### Regressions

Run the gateway, storage and handoff tests with a matching KVM guest.

```sh
OFFSCRIPT_AGENT_TEST_OPTIMIZED=1 scripts/agent-cargo.sh test \
    --features unikernel-local-wal --lib -- unikernel_local_wal:: \
    unikernel_volume:: deploy_move_one_live_wal_volume_and_back \
    --include-ignored --skip measure_ --nocapture --test-threads=1
```

Tests cover a missing reverse route, a wrong bucket, an onward move
after which the intermediate store disappears, recovery of later page
writes, concurrent range readers, EOF clipping, truncated responses,
cache isolation across origins and verified promotion.
The three disconnect cases above were exercised with live Vaultwarden
and a 10 ms simulated RTT. After retry, the destination verified the
vault with the source deploy stopped and the source gateway still up.
