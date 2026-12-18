# Unified SSR, HTTP/Fetch, Method-IC, String-Rope, and Dynamic-Guard Fast Paths

Unified integration and bare-metal `/dev/offscript-ring` CCD0 + hardware PMU
evaluation of four orthogonal compiler and runtime optimization lanes on top of
`43036712f`, together with cross-lane Tier-2 and non-flattening `StringRope`
HTTP/VM egress synergies.

---

## 1. Architectural Summary

### 1.1 Split `L0+L1` Fast HTTP/Fetch & `16 MiB` Host `serve` Heap
- **Static ESM import-graph eligibility (`src/unikernel_vm.rs`):** Bounded local
  ES module graph inspection (`can_use_lazy_vm_request_for_module_entry`)
  unlocks lazy `VmRequest` + `VmHeaders` in `Split L0+L1` `VM_HTTP_EPILOGUE`
  (`CACHE_FORMAT_VERSION = 9`) whenever no module mutates `Request.prototype` /
  `Headers.prototype` or relies on eager `Request` construction side effects.
- **Deferred `Response` materialization & fused `vmEgress(res, 3)` (`src/web_fetch.js`):**
  `Response` keeps `singleK` / `singleV` / `defaultCt` inline, shares canonical
  header-list tuples (`HTML_HDRS`, `JSON_HDRS`, `TEXT_HDRS`, `EMPTY_HDRS`),
  defers `ReadableStream` UTF-8 chunk encoding via `makeLazyTextStream`, fast-paths
  Hono's `new Response(base.body, base)` middleware re-wrap, and extracts
  `[status, headerList, knownText]` in one `vmEgress(res, 3)` crossing.
- **Host `offscript serve` initial GC heap (`src/cli/mod.rs`):** Raised from
  `2 MiB` to `16 MiB` (`CLI_INITIAL_HEAP`, `4 MiB` nursery), matching
  `offscript run` and eliminating old-generation `MarkCompact` thrashing under
  sustained SSR allocation traffic.

### 1.2 Compact `RegExp` Shapes, Non-Plain Method ICs & Inline Leaves
- **Shared compact `RegExp` layout (`crates/wasm-runtime/src/wasm.rs`):**
  Canonical `RegExp` instances share a 1-slot compact `$PropertyShape`
  (`$fs_regexp_shape`, slot `0` = `lastIndex`), and `%RegExp.prototype%` stays
  compact (`$fs_regexp_prototype_shape`) so inline, unit-local, and Tier-2
  method ICs hit on `RegExp` receivers without materializing `Property` cells.
- **Cranelift-inlinable method & length leaves (`src/lookups.rs`, `src/lookups/method_sites.rs`):**
  `< 50` CLIF-op, `<= 3` WasmGC-cast leaves (`unit_method_entry`,
  `unit_array_method_entry`, `string_method_named`, and `Array`/`String`
  `LENGTH_READ_AT` / `LENGTH_SPLIT_AT`) inline directly into Tier-1 and Tier-2
  callers.
- **Inline `RegExp.prototype.test` & fused `s.charCodeAt(k)` (`src/intrinsics.rs`):**
  Branchless 128-bit ASCII character-class bitmap scanning on `$StringBytes`
  and `$StaticString` (`ENCODE_HTML_RULES.test(s)`), plus 3-cast
  `$fs_fused_charCodeAt_1*` call-site fusion preserving member-before-argument
  evaluation order.

### 1.3 SWAR `StaticString` Kind, Rope-First Concat & Iterative UTF-8 Sinks
- **SWAR `StaticString` classification & right-leaf rope tail coalescing
  (`crates/wasm-runtime/src/wasm.rs`):** `fs_static_memory_kind` classifies
  UTF-16 linear-memory literals 4 units (`i64`) at a time; `fs_string_concat`
  and `fs_string_concat_parts` build `$StringRope` trees directly (`>= 48..64`
  units, `depth <= 1024`) while coalescing short (`<= 24` unit) trailing
  one-byte appends into a shared owned right leaf (`<= 64 B`).
- **Zero-flatten iterative rope-to-UTF-8 sinks (`crates/wasm-runtime/src/wasm.rs`,
  `src/http/codecs.rs`, `crates/unikernel-host/src/http_bridge.rs`):**
  - `fs_codec_encode` and `fs_http_utf8_narrow_size` / `fs_http_utf8_put_narrow`
    walk `$StringRope` iteratively via the bounded 64-slot `$fs_utf8_rope_nodes`
    stack (clearing popped slots to `null` so zero GC roots are retained, and
    narrowing `$StaticString` leaves 4 units per loop when `(rope.info & 2) != 0`).
  - For `Split L0+L1` `vm serve`, `fs_rope_utf8_scratch` + `BulkStrings::rope_utf8`
    stream deep (`depth > 4`, `<= 64 KiB`) one-byte `StringRope` `FSB2` replies
    into a lazily allocated reusable `64 KiB` `$fs_egress_utf8_scratch` buffer
    and copy out to Slot 4 in one `with_i8_range` (`0` per-request rope-flattening
    GC allocations).

### 1.4 Inline Dynamic Operator Fast Guards & Direct ESM Binding Globals
- **`WholeModule` localized predicates & bounded inline guards (`src/equality.rs`,
  `src/late_cleanup.rs`, `src/backend.rs`):** `WholeModule` builds emit localized
  `$fs_local_*` predicate leaves, and `late_cleanup` expands bounded inline fast
  guards for `===`/`!==`, `==`/`!= null`, `typeof x === "string"|"function"|"object"`,
  truthiness (`cast_ref_to_i32_bool` / `logical_not`), and short literal
  comparisons inside loops and large functions (`fn_insns >= 560` Whole / `180`
  Split) without pushing medium callers past Cranelift's 2,000-value inlining budget.
- **Direct ESM top-level binding globals (`src/module_bundle.rs`):** Qualifying
  closed-graph `const`/function/class and single-init `let`/`var` module
  bindings lower to direct typed Wasm globals (`$esm_g_*`), bypassing
  `$ModuleNamespace` / `$Scope` indirection across bundled ES module calls.
- **Tier-2 cross-lane integration (`src/tier2.rs`):** `LocalHelperNeeds`,
  `is_self_contained_helper`, and `is_tier2_local_unit_leaf` include
  `$fs_unit_array_method_at` and `$fs_unit_string_method_at` (with
  `$global_array_prototype` and `$global_string_prototype` imports), and Tier-2
  `SiteFeedback::InheritedData` admits compact `$RegExpRecord` receivers inline.

---

## 2. Output Size Gate & Verification Matrix

### 2.1 `.wasm` & `.cwasm` Output Sizes vs `43036712f` (`<= +2.0%` Gate)

| Artifact | Baseline (`43036712f`) | Unified 4-Lane | Delta | Gate (`<= +2.0%`) |
|---|---:|---:|---:|---|
| `minimal.js` (`--link whole` `.wasm`) | `1,024,499 B` | **`1,031,408 B`** | **`+6,909 B` (`+0.67%`)** | PASS |
| `app.mjs` (`--link whole` `.wasm`) | `4,590,744 B` | **`4,672,103 B`** | **`+81,359 B` (`+1.77%`)** | PASS |
| `app.mjs` (`--runtime http --link whole` `.wasm`) | `4,254,877 B` | **`4,313,194 B`** | **`+58,317 B` (`+1.37%`)** | PASS |
| `app.mjs` (`vm serve --whole-program` `.cwasm`) | `23,218,688 B` | **`23,500,720 B`** | **`+282,032 B` (`+1.21%`)** | PASS |

### 2.2 Verification Suites
- `tier2` (`--lib --features unikernel-vm,http`): **7 / 7 passed**
- `unikernel_dynamic::tests` (`--lib --features unikernel-vm,http`): **8 / 8 passed**
- `unikernel_vm::` (`--lib --features unikernel-vm,http`): **22 / 22 passed** (`1` ignored benchmark)
- `offscript-unikernel-vmm --lib` & `--test http_binary_streaming`: **63 / 63** & **4 / 4 passed**
- `js_regressions` (`OFFSCRIPT_AGENT_TEST_OPTIMIZED=1`): **1,044 / 1,044 passed** (`0` failed; includes `web-fetch-fast-path`, `method-ic-nonplain`, `string-rope-ascii-concat`, `inline-dynamic-guards`, `live-tier2-deopt`)
- `Test262` (`OFFSCRIPT_AGENT_TEST_OPTIMIZED=1` across `built-ins/RegExp/prototype/test`, `built-ins/String/prototype/{charCodeAt,concat,slice}`, `language/expressions/{addition,property-accessors,strict-equals,equals,typeof,logical-not}`): **591 / 591** supported variants passed (**`0` regressions**)

---

## 3. CCD0 (`L3#0`, SMT-Idle) + Hardware PMU Bare-Metal `/dev/offscript-ring` Benchmarks

**Setup:** AMD Ryzen 9 7950X, serialized under `flock /tmp/offscript-ring-bench.lock`,
strictly isolated to **CCD0 (`L3#0`)** with SMT siblings `20-23` idle (`1.0 s`
warmup + `1.8 s` timed window wrapped by `perf stat -e instructions:u,cycles:u,task-clock -p <server_pid>`,
medians of 3 runs, `0` HTTP errors and `0` full GCs across all runs):
- **`1W`:** server on `taskset -c 4`, `http-bench` on `taskset -c 1-2` (`c = 16`).
- **`4W`:** server on `taskset -c 4-7`, 3 `http-bench` clients on `taskset -c 1`, `2`, `3` (`c = 64` for `Split L0+L1`, `c = 128` for `--whole-program`).

### 3.1 `1W` (`taskset -c 4`, `c = 16`) — 30-Unit `app.mjs` (`Hono` + `Preact` + `Zod`)

| Mode | Route | `43036712f` `req/s` | Unified `req/s` *(peak)* | Δ `req/s` | `43036712f` `insns/req` | Unified `insns/req` | Δ `insns/req` | VM / CPU `µs` | p50 / p99 (`ms`) | Load PSS (`MiB`) |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **`Split L0+L1` (`TIER2=1`)** | `GET /fixed` | `41,146.7` | **`59,256.0`** *(`59,456.5`)* | **`+44.0%`** | `255,490` | **`142,040`** | **`-44.4%`** | `9.0 / 16.66` | `0.25 / 0.43` | `143.7` |
| **`Split L0+L1` (`TIER2=1`)** | `POST /json` | `24,220.1` | **`36,629.6`** *(`37,095.4`)* | **`+51.2%`** | `405,940` | **`261,452`** | **`-35.6%`** | `19.0 / 26.98` | `0.37 / 0.68` | `144.6` |
| **`Split L0+L1` (`TIER2=1`)** | `GET /ssr?category=compute` | `5,628.0` | **`6,612.6`** *(`6,699.1`)* | **`+17.5%`** | `2,705,022` | **`2,203,612`** | **`-18.5%`** | `144.2 / 149.82` | `2.66 / 4.36` | `150.2` |
| **`--whole-program`** | `GET /fixed` | `73,818.5` | **`73,581.0`** *(`74,257.7`)* | `-0.3%` *(peak `+0.6%`)* | `119,931` | **`116,827`** | **`-2.6%`** | `6.7 / 13.43` | `0.20 / 0.31` | `74.6` |
| **`--whole-program`** | `POST /json` | `42,985.7` | **`42,641.5`** *(`43,502.2`)* | `-0.8%` *(peak `+1.2%`)* | `247,702` | **`237,794`** | **`-4.0%`** | `15.5 / 23.12` | `0.33 / 0.64` | `74.8` |
| **`--whole-program`** | `GET /ssr?category=compute` | `6,989.4` | **`7,332.4`** *(`7,400.9`)* | **`+4.9%`** *(peak `+5.9%`)* | `2,194,500` | **`1,956,472`** | **`-10.8%`** | `127.4 / 134.98` | `2.38 / 3.67` | `78.1` |

### 3.2 `4W` (`taskset -c 4-7`, CCD0 `L3#0`) — 30-Unit `app.mjs` (`Hono` + `Preact` + `Zod`)

| Mode | Route | `43036712f` `req/s` | Unified `req/s` *(peak)* | Δ `req/s` | `43036712f` `insns/req` | Unified `insns/req` | Δ `insns/req` | VM / CPU `µs` | p50 / p99 (`ms`) | Load PSS (`MiB`) |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **`Split L0+L1` (`4W`, `c=64`)** | `GET /fixed` | `156,256` | **`228,967.5`** *(`229,125.5`)* | **`+46.5%`** | `256.1K` | **`142.5K`** | **`-44.4%`** | `9.5 / 17.31` | `0.27 / 0.59` | `168.4` |
| **`Split L0+L1` (`4W`, `c=64`)** | `POST /json` | `93,293` | **`139,437.9`** *(`139,862.7`)* | **`+49.5%`** | `406.8K` | **`261.8K`** | **`-35.6%`** | `19.7 / 28.34` | `0.44 / 0.99` | `171.5` |
| **`Split L0+L1` (`4W`, `c=64`)** | `GET /ssr?category=compute` | `21,921` | **`26,373.9`** *(`26,472.7`)* | **`+20.3%`** | `2,705.0K` | **`2,197.2K`** | **`-18.8%`** | `142.0 / 150.04` | `2.40 / 5.60` | `189.4` |
| **`--whole-program` (`4W`, `c=128`)** | `GET /fixed` | `252,697` | **`258,934.2`** *(`260,400.3`)* | **`+2.5%`** *(3-core client cap)* | `120.5K` | **`117.6K`** | **`-2.4%`** | `7.5 / 15.25` | `0.49 / 0.72` | `92.2` |
| **`--whole-program` (`4W`, `c=128`)** | `POST /json` | `168,671` | **`175,820.4`** *(`176,024.3`)* | **`+4.2%`** | `248.0K` | **`237.8K`** | **`-4.1%`** | `15.2 / 22.52` | `0.70 / 1.39` | `94.8` |
| **`--whole-program` (`4W`, `c=128`)** | `GET /ssr?category=compute` | `27,591` | **`29,954.7`** *(`30,038.3`)* | **`+8.6%`** | `2,173.2K` | **`1,944.8K`** | **`-10.5%`** | `126.3 / 132.13` | `4.02 / 8.39` | `113.2` |

### 3.3 Updated `4W` Comparison vs Deno 2.9 (V8), Bun 1.3 (JSC) & Node.js 26 (V8)
Comparing `app.mjs` (`4W`, `c=128` / `c=64`) against the reference 4-worker
engine measurements in [`benchmarks.md`](benchmarks.md):
- **`GET /fixed`:** Offscript `--whole-program` **`258.9k req/s`** (`92.2 MiB` PSS; `267k+` when client load isn't capped to 3 CCD0 cores) & `Split L0+L1` **`229.0k req/s`** (`168.4 MiB`) — **1.36× and 1.20× faster than Node.js 26 V8 (`190.3k`, `559 MiB`)**, and `86%` of Bun 1.3 (`301.0k`, `429 MiB`) at `4.7×` lower memory.
- **`POST /json` (1 KB Zod `.parse()`):** Offscript `--whole-program` **`175.8k req/s`** (`94.8 MiB`) & `Split L0+L1` **`139.4k req/s`** (`171.5 MiB`) — **1.96× and 1.56× faster than Node.js 26 V8 (`89.5k`, `578 MiB`)**, and **87.6% of Bun 1.3 JSC (`200.7k`, `443 MiB`)** (`74.4%` of Deno 2.9 V8 `236.4k`, `394 MiB`) at `4.2×–6.1×` lower memory.
- **`GET /ssr` (`3,489 B` Preact HTML, 12 cards):** Offscript `--whole-program` **`30.0k req/s`** (`113.2 MiB`, up `+43.1%` from `20.9k` in `benchmarks.md`) & `Split L0+L1` **`26.4k req/s`** (`189.4 MiB`) — closing the SSR throughput gap from `3.16×–3.30×` behind Bun/Node down to **`2.21×` vs Bun 1.3 (`66.1k`, `430 MiB`)** and **`2.31×` vs Node 26 (`69.2k`, `603 MiB`)** (`3.32×` vs Deno 2.9 `99.4k`, `357 MiB`) while using `3.2×–5.3×` less resident memory and providing hardware-isolated Ring-0 microVM sandboxes.

### 3.4 Host `offscript serve` (`16 MiB` Heap), 3-ESM `super_esm` & `renderToString` Stage Check
- **Host `offscript serve` (`1W` on `taskset -c 4`, `app.mjs` `/ssr?category=compute`):**
  - Previous `2 MiB` heap (`--gc-heap-mib 2`): `6,016.1 req/s`, `2,630,167 insns/req` (`p50 = 2.85 ms`, `p99 = 3.49 ms`).
  - New default `16 MiB` heap (median of 3 runs): **`6,847.9 req/s`** *(peak `7,006.0 req/s`, **`+13.8%` median / `+16.5%` peak**)*, **`2,204,325 insns/req`** (**`-425,842 insns/req`, `-16.2%`** old-gen `MarkCompact` instructions completely eliminated; `0.0%` `MarkCompact` samples in `perf report`).
- **3-ESM `super_esm` (`vnode.mjs` + `ssr.mjs` + `app.mjs`, `4W` `Split L0+L1`, `c=64`, `/ssr`):**
  - Reaches **`123,773.9 req/s`** (`TIER2=1`, `super_modules = 2`, `specialized_installs = 19`, `458,554 insns/req`, `VM = 24.9 µs`, `p99 = 1.00 ms`; `125,543.0 req/s` / `465,594 insns/req` at `TIER2=0`), cutting per-request instructions by **`-49.7%`** vs `43036712f` (`912,343 insns/req`, `86,508.8 req/s`).
- **1-Core `renderToString(h(CatalogPage, ...))` Differential Stage Check (`taskset -c 4`):**
  - `(run(4000) - run(1000)) / 3000`: **`1,912,829.0 insns/iter`** (`119.1 µs/iter` = **`8,396 renders/s`** on 1 core). Subtracting from `--whole-program` `/ssr`'s `1,944,844 insns/req` shows the entire HTTP/1.1 + `FSQ2`/`FSB1` ring + Hono router/middleware + iterative rope UTF-8 egress wrapper around Preact SSR now costs only **`~32.0K insns/req` (`1.6%`)**.
  - `OFFSCRIPT_TIMINGS=1` GC telemetry across 4,000 renders: **`122,616 B/iter` (`119.7 KiB/iter`)** young-gen allocation traffic, **`0` full collections**, `117` minor collections (`24.3 µs` avg, **`0.98%` total GC CPU share**).

---

## 4. Remaining `/ssr` Costs & Architectural Recommendations

`perf record -e instructions:u` (`OFFSCRIPT_HTTP_PROFILE=1`, `taskset -c 4`) on
`/ssr?category=compute` shows `fs_string_flatten` (`0.0%`) and `MarkCompact`
(`0.0%`) completely eliminated; the top remaining symbols are:

1. **`_renderToString` (`fs_scalar_body_z-2@2.3933`, `14.17%`)** — Preact's
   large recursive VNode renderer (`> 2,500` Wasm ops), where polymorphic VNode
   / props checks and loop branches execute.
2. **`fs_string_concat_parts` (`6.55%`) & `fs_string_concat` (`5.15%`)** —
   WasmGC struct/tail allocation and type-tag dispatch across ~75 string
   concatenations per 12-card render (`fs_string_put_bytes` at **`4.16%`**).
3. **`cast_ref_to_i32_bool` (`4.20%`)** — Out-of-line truthiness checks inside
   large functions (`_renderToString`) once the per-function flat inline-guard
   cap (`MAX_FUNC_FLAT_GUARDS`) is reached.
4. **`fs_intrinsic_test_1` (`3.60%`)** — Character-class scan in
   `encodeEntities` across every rendered text & attribute string (plus
   `fs_read_named_property_at` at **`3.24%`** on polymorphic VNode/prop shapes).

**Recommended next architectural steps:**
1. **Escape-analyzed / stack-Arena VNode & props scalarization across recursive
   calls:** `h(tag, props, ...)` allocates ~55 short-lived VNode + `props` +
   `children` WasmGC objects (`~119.7 KiB/req`). Specializing `createElement`/`h`
   into a fixed-arity unboxed VNode struct (avoiding `arguments` rest array +
   dictionary/megamorphic `props` clones) would cut both VNode allocation and
   `fs_read_named_property_at` misses.
2. **Thread-local linear/GC string-builder sink recognition for SSR accumulators:**
   Detecting monotonic `html = html + ...` string-accumulator chains across
   helper calls (appending directly into one cursor-tracked `StringBytes` chunk
   list without intermediate `String` / `StringRope` wrapper headers) would
   halve the `15.9%` combined `fs_string_concat*` + `fs_string_put_bytes` share.
