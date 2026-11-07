# Reuse dead chunks for cold preparation tables

Branch `agent/mem-retained`, local control `f9824f09` after the required trunk
merge. This session extends phase reuse to temporary relocation/name-use
storage. The 15% target and an across-script custom-pool win remain unmet.

## Cost and implementation

Base setup has 174,130 compact relocations (696,520 bytes) and 64,372 name
uses (514,976 bytes). They grow/reserve immediately before packed placement,
after the AST is dead. Previously only byte payloads could borrow its pages.

`ferroscript-preparation-buffer::Table` uses allocator-api2 vectors. Large
allocations (at least 128 KiB, alignment at most 16) can borrow byte storage
from the existing pool. A private prefix records the true backing pointer and
Layout. The vector owns initialized elements; growth copies them exactly as
before, and drop/shrink return only empty storage. Highly aligned, small,
unregistered and warm tables use native allocation/reallocation. An allocator
mode is captured per table, so later idle release, hints or cross-thread drops
cannot reinterpret its allocation. Wide relocation fallback remains native.

The pool keeps one output-sized block (at most 8 MiB) plus small table-sized
blocks, capped at 10 MiB total inside the existing **64 MiB per-thread** scratch
budget. Completed scripts trim that shared budget; two-second idle expiry and
explicit release still reclaim unused storage. Live ASTs suppress returns.
Packed placement releases remaining unused blocks even after a successful
loan. Requests above the 8 MiB block ceiling discard an unusable reserve.
The bounds cover cached backing capacity, not live leases or allocator rounding.

The standalone jemalloc CLI selects native tables at startup, thread-safely,
without changing malloc policy. Testing pooled tables there added about
200–350 page faults with flat RSS; reducing a 16 MiB prototype reserve to
10 MiB did not remove that cost. Its existing native allocator already reuses
these blocks. CLI byte/arena reuse stays at its previous 8 MiB reserve.
System/glibc embeddings use table reuse by default on registered cold compilers.
The existing large-parse guard keeps native warm behavior across scripts.

There is no new source root, decoded representation, guest copy, wire format,
cache identity or JavaScript behavior. Vendored AST table fields now use the
internal wrapper; their mutation/iteration order remains unchanged. The
allocator mode adds a byte plus padding to each vector handle. A pooled loan
adds a pointer/Layout prefix plus alignment, and can own up to twice its
requested bytes. RSS measurements include those live capacities. Lower malloc
traffic alone is not an RSS claim.

## Measurements

CPU 14 under `/data/ferro-agents/tools/.measure-cpu-14.lock`, one compiler and
Rayon thread, fixed runtimes warm and script units cold. All builds used
`agent-cargo.sh`, release-equivalent test262 profile overrides, and test262-cache;
exact flags, binaries and raw samples are in `target/reuse-phase/`. Build work
is excluded. The probe uses System/glibc; the CLI uses its normal jemalloc policy.
Frozen supplied main resolves to `8d575829`; main-relative deltas include other
merged work and cannot be attributed solely to this change.

Nine interleaved process samples (`tools/rss-measure.py`), median faults and
least peak KiB:

| Source | Faults before → after | Peak KiB before → after |
| --- | ---: | ---: |
| base.js | 16,863 → 16,560 (-1.8%) | 72,312 → 71,744 |
| typescript.js | 23,885 → 23,764 (-0.5%) | 97,508 → 97,556 |

Treat small RSS changes as noise; the host's small-process floor varies by
2–3 MiB. No general RSS or wall-time win is claimed.

Seven-run `tools/vs-quickjs.py`, cells are faults / least peak MiB:

| Workload | Supplied main | Local control | Candidate | QuickJS-NG |
| --- | ---: | ---: | ---: | ---: |
| base preparation | 18,042 / 71.8 | 16,854 / 70.7 | 16,491 / 72.8 | 8,604 / 34.9 |
| TS preparation | 25,181 / 96.6 | 23,886 / 95.3 | 23,537 / 97.7 | 16,637 / 66.2 |
| page | 16,541 / 64.8 | 16,528 / 65.9 | 16,521 / 65.7 | 8,651 / 35.0 |

Eleven alternating-order page pairs: faults 16,538 →
16,573; least peak KiB 67,220 → 65,368;
user+sys 151.6 → 154.4 ms.

Three Bowser-config total windows (`bench/tier0/prepare-measure.py`):

| Source | Instructions before → after | User faults before → after | Cycles before → after |
| --- | ---: | ---: | ---: |
| base.js | 880,297,859 → 880,707,449 | 13,289 → 12,995 | 472.9M → 476.5M |
| typescript.js | 1,338,082,082 → 1,337,292,450 | 17,351 → 17,075 | 787.1M → 790.4M |

CLI ELF size changes by +37,568 bytes; `.text` grows 10,752 bytes and
`.rodata` shrinks 64 bytes (ELF section sizes, not resident-code measurements).
Generated Wasm remains 285,282 / 355,899 bytes, native entry text 4,096 bytes.
Five-pair checks after two warm preparations per process: base.js: 23,401 → 23,285 faults, 318.5 → 329.4 ms user+sys; typescript.js: 37,504 → 37,203 faults, 524.6 → 523.8 ms user+sys.
Warm measurements do not establish an across-script custom-pool benefit.

## Validation and remaining work

All 20 focused memory tests (including poisoned-page typed reuse, alignment, drop
counts, clone/grow/shrink, cross-thread destruction, idle expiry and the 9 MiB
unusable-reserve boundary), the explicit native-table test and all seven
link-record tests pass. Test262 `language/statements/block`: 40/40 normal and
40/40 optimized variants. A generated 20,000-function script checks calls,
reflection and object key order through cold and repeated preparation/link/run
and the tiered CLI. Its 160,048 relocations and 80,024 name uses each exceed
128 KiB. A deliberately throwing probe script exits nonzero, confirming that
these checks propagate failure. Agent and diff checks pass. An accidentally unfiltered
library run was stopped; no full checkpoint was completed.

Guest-memory writes, final payload shrinking, unpooled preparation tables and
runtime startup remain. Borrowed table capacity may exceed its logical vector
capacity; allocator-api2 does not expose extra returned storage as capacity.
Re-profile those owners before extending allocation interception. Preserve the
native guard and per-thread/idle bounds; validate larger payloads and concurrent
hosts in the integrator gates. Checkpoint/perf gates are pending.
