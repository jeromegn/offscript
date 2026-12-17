# Per-Site Object-Literal Shapes, Guarded Non-Leaf Inlining, and Scalar Replacement

Offscript's AOT compiler optimizes ordinary JavaScript object literals, small
helper/factory functions, and short-lived wrapper/destructuring records from
Request #1 — with zero warmup, zero profiling pass, and full ECMAScript
observable semantics.

The static pipeline runs three cooperating layers across `crates/wasm-runtime`
and `src/`:

1. **Pass 1 — Per-site `$PropertyShape` globals for `1..=6`-key object literals**
   ([oxc.rs](../crates/wasm-runtime/src/oxc.rs),
   [wasm.rs](../crates/wasm-runtime/src/wasm.rs),
   [compact_properties.rs](../src/compact_properties.rs))
2. **Pass 2 — Expanded guarded `spec_inline` for object-constructing and
   helper-calling functions** ([call_protocol.rs](../src/call_protocol.rs),
   [spec_inline.rs](../src/spec_inline.rs))
3. **Pass 3 — Post-inlining WAT object-literal scalar replacement**
   ([js_scalar.rs](../src/js_scalar.rs), wired into
   [backend.rs](../src/backend.rs) and [units.rs](../src/units.rs))

---

## 1. Cost Model and Architecture

### 1.1 Per-Site `$PropertyShape` Caching (`1..=6` Keys)

Previously, user-script object literals with `1..=6` static keys hashed into a
shared 256-slot `$fs_literal_shapes` table and called `$fs_new_literal`, which
pushed 7 scalar arguments (`packed_count_slot` + `k0..k5`) and verified up to
6 key pointers on every allocation — or suffered hash collisions across larger
applications (such as 39-module Hono + Preact + Zod bundles).

`WasmTranslator::oxc_site_literal` now assigns each user-code `1..=6`-key shaped
object literal its own mutable `(global $fs_new_site_<ns>_<id> (mut (ref null
$PropertyShape)))` (matching wide `>6`-key literals while keeping the prelude on
the compact shared helper):

- **Cold first execution:** Calls `$fs_init_literal_site_{1..6}`, walking
  `$fs_property_transition` once from `$fs_empty_property_shape` (or recording a
  dictionary sentinel shape with `id = -1` if transitions overflow) and storing
  the resulting agent-wide `$PropertyShape` into `$fs_new_site_*`.
- **Steady state:** Checks `ref.test null` on `$fs_new_site_*` and calls
  `$fs_object_with_site_shape(values, shape, count)` directly — zero key-array
  verification, zero 256-slot collisions, and zero extra Wasm locals (`values`
  remains on the operand stack).
- **Realm & reset safety:** `$PropertyShape` encodes only key layout (`keys`,
  `id`), while `$fs_object_with_site_shape` stamps the running realm's
  `$global_object_prototype` on every allocated `$Object`, preserving
  cross-realm `Object.getPrototypeOf` identity (`$262.createRealm()`). Unit and
  REPL cell resets clear `$fs_new_site_*` globals automatically.

### 1.2 Guarded Non-Leaf JS Function Inlining (`spec_inline.rs`)

Previously, `spec_inline` required callees to carry `call_protocol::LEAF`,
excluding small factories (`const OK = (v) => ({ status: "valid", value: v })`),
VNode/options constructors, destructuring helpers (`function f({ a, b })`),
predicates (`isValid(r)`), and unary string coercions.

`call_protocol::INLINE_ELIGIBLE` and `spec_inline::Lowerer` extend guarded
`inline_target` inlining (still bounded by `MAX_CALLEE_INSNS = 128`,
`MAX_CALLER_INSNS = 560`, and `LARGE_CALLER_GROWTH = 320` to stay within
Wasmtime's 2,000-value Cranelift inlining budget) to functions that:

- Construct shaped object literals (`$fs_new_site_*` +
  `$fs_object_with_site_shape`, `$fs_new_literal`, wide site shapes, and empty
  `$create_object_literal(0)`), fixed `$ValuesArray` arrays, and boxed numbers;
- Perform guarded site-cached own-property reads (`$fs_property_at`,
  `$fs_property_split_at`, `$fs_unit_read_at`, `$fs_element_other`), tagging
  lowered own-key reads with a zero-cost `INL_KEY_MARKER` (`i32.const <key_addr>;
  drop`) so Pass 3 can recover static property keys without re-solving displaced
  unit data addresses;
- Execute destructuring non-null checks (`$require_object_coercible`), type and
  equality predicates (`typeof`, `===`, `Boolean`), and pure string conversions
  (`$fs_add_empty_string`, `$fs_concat_string`); and
- Null GC temporary locals (`ref.null any; local.set $tmp`) immediately after
  initializer evaluation.

Every inlined site remains guarded by `inline_target` (callee code identity,
realm, and strictness) and branches to `$fs_inl_bail` on any miss, calling the
original `$fs_scalar_body_*` before the call-site marker so `Error.stack`
line/column frames remain exact.

### 1.3 Post-Inlining WAT Object-Literal Scalar Replacement (`js_scalar.rs`)

Running after `spec_inline` (and before `function_splitting`, `local_slots`, and
`late_cleanup` across `backend.rs` and `units.rs`), `js_scalar::run` eliminates
`$PropertyValuesArray` and `$Object` allocations for non-escaping shaped object
literals (`<= 32` sites/function, controllable via `OFFSCRIPT_JS_SCALAR=0`):

- **Form 1 — Direct intra-function literals:**
  `const o = { a: e0, b: e1 }; return o.a + o.b;` (including nested literals
  `{ inner: { x, y }, scale }` solved inner-first across fixed-point iterations
  and dropped side-effecting literals `({ a: f(), b: g() })`). Evaluates all
  initializers `e0..e_{k-1}` in exact source order into typed scratch locals
  (`anyref` / `f64`), replaces every static own-key read `o.k_i` with the
  corresponding scratch local, folds `typeof o` (`"object"`), truthiness
  (`Boolean(o)` when unshadowed, `!o`, `!!o`), nullish checks (`o == null`,
  `o === null`, `o === undefined`), and destructuring non-null checks, and emits
  zero heap allocations.
- **Form 2 — Producer-inlined `inline_target` factories:**
  `const r = OK(x); if (isValid(r)) use(r.value);` where `OK`'s inlined fast
  path constructs a shaped literal into `$fs_direct_result`. Tracks a fast-path
  `$hit_flag` (`i32`): on `$hit_flag == 1`, skips allocating `$Object` /
  `$PropertyValuesArray` and reads `$field_i` directly; on the cold fallback pad
  (`$hit_flag == 0`), performs the normal property read on the materialized
  return value.
- **Form 3 — Consumer-inlined call-argument literals:**
  `destructurePair({ a: x, b: y })` where the argument literal is dead after an
  `inline_target` block whose fast path only reads static own keys / predicates.
  Evaluates field expressions once before `inline_target`, reads `$field_i` on
  the hot path with zero allocation, and sinks `$Object` materialization solely
  into the cold `$fs_inl_bail` and `$fs_other_target` fallback pads.

#### Soundness & Bounded Retention Guarantees

- **Prototype & multi-realm safety:** Reading any property key `K` *not* among
  the literal's own static keys `[k_0..k_{k-1}]` conservatively marks the
  literal as escaping, so `Object.prototype` getters (which observe `this` as a
  materialized `$Object` with all own properties intact) and multi-realm
  prototypes remain 100% spec-compliant. Because object-literal field
  initializers use `[[DefineOwnProperty]]` rather than `[[Set]]`, own data keys
  shadow `Object.prototype` setters without invoking them.
- **Mutation & control-flow safety:** Any property write, dynamic computed key
  access, `delete`, `Object.keys` / reflection, spread, closure capture, loop-carried
  live range where reassignment or partial read occurs, or unhandled instruction
  conservatively preserves real allocation.
- **Zero GC root retention:** Every `anyref` scratch local introduced by
  `js_scalar` is explicitly nulled (`ref.null any; local.set $field_i`) at the
  end of the replaced object's live range so temporary values cannot stay rooted
  across subsequent GC safepoints.

---

## 2. Measured Performance & Code Size

All benchmarks were executed on an idle AMD Ryzen 9 7950X (`Linux 7.3.8`,
`/dev/offscript-ring` v3, serialized under `flock /tmp/offscript-ring-bench.lock`,
server pinned to `taskset -c 12` or `12-15`, load generators on `taskset -c 6-11`).

### 2.1 Code Size and Compile Time (`perf-gate.py` Compliance)

| Target | Baseline / Without Pass | With Option 1a | Delta | Compile Time |
| --- | ---: | ---: | ---: | ---: |
| `app.mjs` (`Variant::Http` `.wasm`, 39 ES modules) | `4,226,225 B` (`b2d9c605c`) | **`4,246,281 B`** | **`+0.47%`** (`< 2%` gate) | `0.969 s` |
| `app.bundle.js` (`Variant::Http` `.wasm`, 221 KiB bundle) | `4,057,433 B` (site-only) | **`4,069,486 B`** | **`+0.30%`** (`< 2%` gate) | `0.876 s` |
| `examples/http/ssr.js` (`Variant::Http` `.wasm`) | `1,941,910 B` | **`1,941,910 B`** | **`0.00%`** | `0.409 s` |
| `tests/js/scalar-object-literals.js` (`.wasm`) | `3,579,915 B` (`JS_SCALAR=0`) | **`3,579,242 B`** | **`-673 B` (`-0.02%`)** | `0.693 s` vs `0.702 s` |
| `scalar_micro.js` (`.wasm`) | `1,029,311 B` (`JS_SCALAR=0`) | **`1,029,039 B`** | **`-272 B` (`-0.03%`)** | — |

### 2.2 Scalar Replacement Workload (`2,000,000` Iterations: Nested Literal + Inlined Argument Destructuring + `OK`/`isValid` Factory)

| Execution Mode | `OFFSCRIPT_JS_SCALAR=0` (Site Shapes + `spec_inline` only) | `OFFSCRIPT_JS_SCALAR=1` (Full Option 1a) | Measured Improvement |
| --- | ---: | ---: | ---: |
| Host `offscript run` (median of 5 runs) | `146 ms` (`[147, 154, 146, 146, 146]`) | **`89 ms`** (`[90, 89, 89, 89, 94]`) | **`-39.0%` wall time (`1.64×` speedup)** |
| CPL3 Ring `offscript vm run --vm-stats` (`kvm_run`) | `150,027 µs` (`exits=1, traps=0`) | **`93,229 µs`** (`exits=1, traps=0`) | **`-37.9%` guest time (`1.61×` speedup)** |

### 2.3 Full Hono + Preact + Zod Storefront (`app.mjs`)

*(Note: Most VNode and Zod result objects in `app.mjs` escape into parent VNode
children arrays or cross dynamic indirect callbacks, so `app.mjs` primarily
exercises Pass 1 per-site `$PropertyShape` caching and Pass 2 non-leaf
`spec_inline`.)*

| Configuration | Route | Baseline (`b2d9c605c`) | Option 1a | Notes |
| --- | --- | ---: | ---: | --- |
| `1W` Host standalone (`perf stat`, `c = 32`) | `GET /ssr?category=compute` | `2,866,018 insns/req` (`siteonly`) | **`2,859,747 insns/req`** (`5,297 req/s`, `IPC 3.081`) | `-6.3K insns/req` & `-10.4K cycles/req` from Pass 2+3 (`-180K insns/req` vs pre-unified `~3.04M`) |
| `1W` Host standalone (`perf stat`, `c = 32`) | `POST /json` (Zod) | `302,334 insns/req` | **`302,432 insns/req`** (`33,581 req/s`, `IPC 2.620`) | Parity (escaping Zod parse trees) |
| `4W` Host standalone (`c = 128`) | `GET /ssr?category=compute` | `20,711 req/s` | **`20,742 req/s`** (`51.6 MiB` PSS) | `+0.1%` |
| `4W` Host standalone (`c = 128`) | `POST /json` | `135,150 req/s` | **`137,465 req/s`** (`51.6 MiB` PSS) | **`+1.7%`** |
| `4W` Host standalone (`c = 128`) | `GET /fixed` | `234,466 req/s` | **`241,741 req/s`** (`51.3 MiB` PSS) | **`+3.1%`** |
| `4W` Ring `--whole-program` (`Variant::Script`, pre-1b) | `GET /ssr?category=compute` | `21,906 req/s` (`122.4 MiB` PSS) | **`21,996 req/s`** (`171.4 µs` VM, `119.0 MiB` PSS) | `+0.4%`, `-3.4 MiB` PSS, `gc_fulls = 0` |
| `4W` Ring `--whole-program` (`Variant::Script`, pre-1b) | `POST /json` | `99,268 req/s` | **`99,568 req/s`** (peak `101,133`, `31.2 µs` VM) | `+0.3%`, `gc_fulls = 0` |
| `4W` Ring `--whole-program` (`Variant::Script`, pre-1b) | `GET /fixed` | `158,136 req/s` (`16.9 µs` VM) | **`160,489 req/s`** (`16.5 µs` VM, `95.3 MiB` PSS) | **`+1.5%`**, `gc_fulls = 0` |

---

## 3. Verification Matrix

- `scripts/agent-cargo.sh test --lib -- js_scalar spec_inline compact_properties`: **all unit tests passed**
- `OFFSCRIPT_AGENT_TEST_OPTIMIZED=1 scripts/agent-cargo.sh test --test js_regressions`: **1,039 passed, 0 failed** (including [tests/js/scalar-object-literals.js](../tests/js/scalar-object-literals.js))
- `scripts/agent-test262.sh --path language/expressions/object`: **2,252 passed, 0 failed**
- `OFFSCRIPT_AGENT_TEST_OPTIMIZED=1 scripts/agent-test262.sh --path language/expressions/object`: **2,252 passed, 0 failed**
- `/sys/module/offscript_ring/parameters/{vms,pinned_pages,table_pages}`: **`0 / 0 / 0`**
