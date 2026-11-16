# WebAssembly ES module loading

Binary module answers participate in the existing cyclic module loader. Both
source and evaluation phases are implemented. No imports are rewritten to
JavaScript `instantiate()` calls. Ordinary JS modules retain their existing
parser, compilation cache, environments, graph scheduling and live bindings.

## Embedding API

Before:

```rust
fn load_module(&mut self, referrer: &str, specifier: &str,
               kind: ModuleKind) -> ModuleAnswer;
enum ModuleAnswer {
    Ready { key: String, url: String, source: String },
    Failed(String),
}
```

After:

```rust
fn load_module(&mut self, realm: RealmId, referrer: &str, specifier: &str,
               kind: ModuleKind) -> ModuleAnswer;
enum ModuleAnswer {
    Wasm { key: String, url: String, bytes: std::sync::Arc<[u8]> },
    Ready { key: String, url: String, source: String },
    Failed(String),
}
```

`RealmId` remains the embedder-supplied `u64`. The default loader still returns
`Failed`; `ModuleKind::{JavaScript, Json, Text}` is unchanged. The historical
`JavaScript` variant denotes an ordinary JavaScript-or-Wasm request. Answer
`Wasm` only for a response whose declared MIME essence is `application/wasm`;
answer `Ready` for JavaScript. URLs, suffixes and magic bytes never select the
format in the engine. JSON/text type attributes do not select Wasm.

The existing low-level `jawsm::WasmTranslator::translate_oxc_module(...)`
signature is unchanged. An additive `translate_oxc_module_sources` method takes
the same arguments plus `sources: Option<&str>` (private JSON metadata); only
source-bearing units use it. This keeps ordinary unit registration unchanged.
The private adapter hook `__es.module_import(referrer, specifier, options)` now
accepts a fourth `phase` argument: `16` for source, omitted/undefined for
evaluation. Existing ordinary import calls retain their three arguments;
embedders replacing that private hook must handle the source phase. Prefer the
Rust loader API for new integrations.

The CLI filesystem host has no HTTP response headers. Its optional
`FERROSCRIPT_MODULE_CONTENT_TYPES` environment variable names a JSON object
mapping canonical absolute file paths to declared MIME types. There is no
implicit `.wasm` rule. The manifest is read only on the first module request;
it is limited to 1 MiB / 16,384 entries. Browser/server embedders do not need
this CLI configuration: they answer with their response's declared type.

## Source phase and policy

Oxc already parses static `import source m from "specifier"` and dynamic
`import.source("specifier", options)`. This branch lowers both through
`Host::load_module`. Deferred imports remain unsupported. Source bindings are
immutable local bindings, including when re-exported. Loading source does not
load its dependencies, instantiate it or execute its start function. The
Module object has the importing realm's intrinsic prototype, independent of
replaceable globals and constructors.

The host must enforce loading policy (including CSP `script-src`) for the
supplied realm before returning any module answer, on every fetch/cache hit.
The engine also checks `allow_dynamic(realm, DynamicKind::ModuleLoad)` before
asking. ESM compilation does **not** call `allow_web_assembly`: that hook
implements byte-compilation permission, including unsafe-eval /
wasm-unsafe-eval. The proposal's
[CSP integration](https://github.com/WebAssembly/esm-integration/blob/main/proposals/esm-integration/README.md#content-security-policy)
requires `script-src` for both import phases, rather than that byte gate.

## Evaluation records and errors

The [ESM integration draft, section 10](https://webassembly.github.io/esm-integration/js-api/index.html#esm-integration)
provides the algorithms implemented here. Fetching validates bytes
(`CompileError`), enables js-string builtins and
`wasm:js/string-constants`, and validates reserved import/export names
(`LinkError`). JavaScript has no source-phase object (`SyntaxError`);
incompatible type attributes fail with `TypeError`. Host failures use a
separately tagged throwing channel, never a string that could alias a cached module key.
Failed loads remain failed when another graph subsequently imports the record;
invalid JS parses do not publish a successful host-loaded key.

Evaluation-phase loading creates the Wasm record's requested modules from its
external imports. These use the same host, per-realm module map and recursive
loading/linking algorithms as JS. Source-phase bindings do not enter this
evaluation graph. All loading/linking completes before any module executes.
Evaluation follows the existing cyclic-module DFS and top-level-await
scheduler: an async JS dependency completes before its Wasm importer. A start
function runs during the Wasm record's execution. Wasm-to-Wasm imports use raw
external values, including global addresses; Wasm-to-JS imports read bindings
at execution. A Wasm cycle whose imported instance is still empty throws
`LinkError`; a JS binding still in its TDZ throws `ReferenceError`.

Exports use the existing module environment and namespace machinery. Mutable
Wasm globals have a private reader environment so namespace reads, direct
imports and JS reexports remain live. Their successful read path does not add
a branch to ordinary JS module binding reads. Immutable representable globals
are initialized once. v128 and other unrepresentable globals remain in the
TDZ, including on namespace property access. `WebAssembly.namespaceInstance`
accepts genuine Wasm namespaces only, returns their instance (undefined before
execution), and preserves identity. The cyclic regression obtains the namespace
from a JS dependency before the Wasm record executes; its empty instance slot
is represented as `undefined`, following the draft algorithm's direct return
of that slot rather than adding a pre-instantiation exception. A private GC marker on the namespace's
internal handler cannot be forged by author properties or namespace proxies.
Builtins stringify as native code.

## Ownership, cache keys and bounds

Module records, environments, source wrappers, instances and namespaces belong
to the requesting Realm Record's module map. A function called across realms
imports in its defining realm, following the existing function-realm switch.
Module constructors and prototypes come from private realm intrinsics; replacing
`globalThis.WebAssembly` cannot redirect loading.

Only compiled immutable Wasm metadata/code can be shared across realms. The
store's lazily allocated ESM state has a SHA-256-of-all-bytes cache, domain
separated for these fixed compilation options, whose values are **weak** Rust
references. Host keys still identify records according to the existing loader
contract, not compiled code. Identical URL/length with different bytes in
separate realms cannot reuse the wrong code. Every request, including a loaded
key or compiled-code cache hit, passes the requesting realm's load-policy hooks.

The ESM state is created only on the first binary answer. A valid source record
owns one private JS-ABI bridge function; neither that function nor its scope is
held in the shared Rust cache. The namespace brand's GC type lives in the
optional native WebAssembly unit. Core uses its existing dispatcher and JS
call ABI: ESM requires no new Core function, type or export, or a separate
external-table bridge slot. The compiler-only namespace-loader carrier is
folded into the existing dispatcher before emission. There is no ESM map,
per-record backing array or author Wasm instance at startup or for ordinary JS
imports. Limits are 8 MiB per binary, 256 new Wasm
record attempts per store, and 64 MiB cumulative newly compiled native image plus
metadata. Failures consume attempt budget; excess attempts throw uncached
`CompileError` without publishing another key or URL. The SHA map consequently
has at most 256 entries, including dead weak entries. Budgets are conservative
store-lifetime counters, not refunded on collection. Host-owned response bytes
are temporary; the default CLI bounds reads before allocation. Instance and
external-value limits are the existing WebAssembly service limits.

The weak compiled-code cache contains no guest roots. Dropping a realm releases
its source records/Module wrappers and compiled code once no other source object
uses it. A Browser-variant collector test repeats creation, source loading and
collection three times and checks that only the parent Realm survives and the
weak compiled-code cache has zero live values. The test isolates module
ownership from unrelated caches. The later field-cache realm fix, merged from
main at `7e17caf2`, covers property-site ownership separately; see
[field-cache realm tests](field-cache-realms.md). Existing native instance/function wrapper identity caches retain
their documented store lifetime and limits; this change does not enlarge them.
The namespace's `JSTag` is now materialized only when that property is read:
source-only loading must not root its realm through an unrelated tag cache.

## Regressions

Existing embedding/realm Rust test modules cover static/dynamic source imports,
source reexports, misleading URL extensions, source-only dependency isolation,
JS/Wasm and Wasm/Wasm cycles, mutable live globals and JS reexports, namespace
and instance identity, v128 TDZ, top-level-await dependencies, compile/link/load
error stages and retries, reserved names, import attributes, native builtins,
poisoned public constructors, key/error collisions, cache-hit policy, SHA keys,
quotas, cross-realm source/namespace/instance prototypes, callee realm identity,
and collection of dead source-only realms. A no-binary-state test imports an
ordinary JS graph under a poisoned optional metadata prototype and confirms no
ESM state was allocated; it also checks literal/regexp eval after a load error.
The same tests run with native scripts, threshold 2 and threshold inf;
Browser-specific tests are included.
All eleven focused tests pass at each setting. As documented in the engine's
modules-tiering gap, module bodies themselves remain native; lazy importing scripts and their callbacks exercise both other
execution policies. No Test262 run or vendored suite source is added.

## Conformance receipt

Reference: `c5519b19402fd2cedcf8bf0bc4552ef942101d23`. WPT snapshot:
`daaca7cbc962aa68b2d23528ffc353ea19de7833`, copied under `target/` from the
existing checkout. Full actual-loader run (`--include-esm` and the rebuilt
same-store realm host): **1,262 passed / 55 failed**, three source-phase setups
failed, three browsing-context files blocked, no pending assertions/timeouts.
The ESM group is **2 passed / 25 failed** before the three failed setups.

Candidate: **1,295 passed / 30 failed**, ESM **35 passed / 0 failed** across
15 files. No setup failures, pending assertions or timeouts; no previously
passing assertion was lost (compared PASS names per original file). The extra
eight assertions were hidden by the three baseline setup failures. Remaining
failures are the unchanged 20 JSPI, eight shared-memory and two older-IDL
Module-prototype expectations. The latter expect direct Function/Object
prototype parents rather than the module-source proposal's prototype chain.
Receipts are under `target/wasm-esm/wpt-{baseline,latest-main}/` and
`target/wasm-esm/wpt-comparison-latest-main.json`.

`functions/entry-different-function-realm.html`, `functions/entry.html`, and
`functions/incumbent.html` remain blocked on real browsing contexts: window
creation/navigation, nested frames, entry/incumbent settings, and postMessage
source identity. Bare realms and a shim cannot provide these semantics.

## Reproducing the actual-loader run

Use the existing pinned WPT checkout; do not fetch a newer revision. For the
CLI test host, declare fixture response types explicitly (the fixture server's
Wasm resources have `application/wasm` responses):

```sh
python3 - <<'MIME'
import json
from pathlib import Path
root = Path('target/web-assembly-wpt').resolve()
Path('target/wasm-esm/wpt-content-types.json').write_text(json.dumps({
    str(path): 'application/wasm' for path in root.rglob('*.wasm')
}))
MIME
FERROSCRIPT_MODULE_CONTENT_TYPES="$PWD/target/wasm-esm/wpt-content-types.json" \
python3 benchmarks/web-assembly/wpt.py --checkout target/web-assembly-wpt \
  --binary target/wasm-esm/candidate \
  --realm-binary target/test262/examples/web_assembly_wpt \
  --include-esm --jobs 1 --out target/wasm-esm/wpt-final
```

This fixture configuration is a host MIME declaration, not an engine suffix
heuristic. The CLI regression deliberately loads binary `binary.js` and
JavaScript `javascript.wasm`, and rejects undeclared binary input and an
explicit incompatible `text/plain` response. It runs twice to exercise unit
cache reloads. Browser and server hosts supply their response types directly
through `ModuleAnswer`.

## Cost model and cold paths

Fetch/compile/link is paid once per new module record; cached reads keep the
existing module-map identity rules. Only new binary keys hash their complete
bytes. Source-only loading creates no dependency arrays, environment or
instance. Evaluating a Wasm record materializes metadata, environment slots
and requested-module arrays proportional to that binary's actual imports and
exports. Mutable global reads use the existing native global service on every
read so mutations from Wasm or the JS API stay observable; ordinary JS binding
reads gain no such call or branch.

Binary answers are built as their final null-prototype records in Rust, without
a temporary tuple and JS-side copy. Ordinary JS answers require no extra native
call or allocation to distinguish them. Source-import metadata is installed by the source-bearing compiled unit
through a private native operation after ordinary record registration. The
ordinary registration function and metadata format match main. The additional
metadata contains arrays with own entries, so absent optional fields never
consult inherited getters. The source phase reuses the existing import
reaction; it adds no Core callback definitions or captured state to ordinary
imports.

Successful recursive graph loading has no new catch region. It temporarily uses
the record's existing DFS field as an immediate active-load marker, resets it
on success, and the existing outer error paths mark only the active ancestry.
A completed sibling remains independently loadable after another dependency's
failure. This avoids snapshot/scope work per node without retaining a new
path array or per-record bookkeeping field.

The initial implementation measured +0.090% empty presence and +1.17% on the
ordinary JS graph. Removing unused Core type/function registration, reusing
the existing call ABI, eliminating the tuple copy and removing recursive catch
regions addressed the changed path. These are whole-process effects; the
measurements do not exclusively assign every saved instruction to one helper.

The merged-tree presence receipt is `target/wasm-esm/presence-latest-main/results.json`:
101 alternating pairs on pinned core 3, both release binaries, warmed separate
runtime/program caches, default tier threshold (1000), identical workloads.

| Workload | Reference instructions (median) | Candidate | Paired change | Paired bootstrap 95% interval |
| --- | ---: | ---: | ---: | --- |
| Empty | 21,890,233 | 21,881,685 | -0.03647% | -0.03931% to -0.03447% |
| Warm page | 122,704,992 | 122,425,424 | -0.22807% | -0.22868% to -0.22668% |

Both satisfy the +0.05% instruction limit. Counters include process startup and
teardown, not compilation from an intentionally cold cache. Page source is
`/data/ferro-agents/shared-bench/page.js`; source/binary SHA-256 values and each
raw counter are in the receipt.

## Ordinary graph and anonymous memory

The JS-only graph has 64 leaves sharing one dependency, a two-module cycle and
an entry (68 records total). It prints 3108. Twenty-one alternating repetitions
on core 3, after two warm runs per engine, use the same source and separate warm
caches. Receipt: `target/wasm-esm/loader-memory-latest-main/{results,comparison}.json`.
The merged candidate includes main's field-cache realm change `7e17caf2` and
linked-name index initialization fix `6a993e8a`; the
reference is the original `c5519b19` binary. The following instruction counts
include a common `timeout` process as well as the engine; the 101-pair presence
counts above measure the engine directly.

| Workload | Reference instructions | Candidate | Reference sampled RssAnon peak KiB | Candidate |
| --- | ---: | ---: | ---: | ---: |
| Empty | 23,515,074 | 23,507,425 | 3,552 | 3,636 |
| Warm page | 124,330,423 | 124,051,571 | 15,888 | 15,976 |
| JS graph | 57,284,455 | 57,717,890 | 6,148 | 6,124 |

The graph retains a **+0.757% median-instruction increase** (+0.755% median
paired change, 95% interval +0.742% to +0.758%). It is not instruction-neutral.
Task-clock medians are 14.81 → 14.83 ms; the paired median is +0.197% with a
-1.73% to +2.25% interval, so these runs do not establish a CPU-time slowdown.
This residual is reported, rather than treating a noisy timing result as proof
of zero cost. The probes do not exclusively isolate it from the merged main
change or all generated-code/layout effects.

RssAnon was sampled every 1 ms through `/proc/PID/status` on the exact child
process; sampled peaks are lower bounds. Reference/candidate ranges are
3,176–3,884 / 3,188–3,892 KiB (empty), 15,484–16,108 / 15,420–16,096 KiB
(page), and 5,948–6,232 / 5,960–6,244 KiB (graph). The median changes are
+84 / +88 / -24 KiB, within the overlapping observed ranges. Maximum observed sampled peaks differ
by +8 / -12 / +12 KiB, respectively; these short-process samples do not prove
a private-memory increase or exact equality. File caches were
primed deliberately by the warm runs and were not evicted between alternating
visits. Whole-process RSS is not used to infer private memory. The ordinary
module regression also checks that the ESM state stays absent.

## Validation receipt

All checks use `scripts/agent-cargo.sh`, bounded foreground scopes
(`MemoryMax=24G`, `MemorySwapMax=0`) and explicit timeouts. No Test262 run,
agent-script change, new integration-test binary, vendor Wasmtime change,
third-party source import, push or other-branch merge was performed. The WPT
checkout is the explicitly authorized copy under ignored `target/`.

| Check | Result |
| --- | --- |
| Focused ESM tests, native | 11 passed, including Browser policy/realm and collection tests |
| Focused ESM tests, threshold 2 | 11 passed |
| Focused ESM tests, threshold inf | 11 passed |
| Library, merged main `6a993e8a` | 615 passed, 31 ignored, 0 failed |
| CLI | 28 passed, 0 failed |
| Repository gate | Every metric passed, including stricter score/compile limits |
| JS regressions, final merged tree | 874 passed, 0 failed (default unoptimized selection) |
| JS regressions, default + unoptimized before final index merge | 1,746 passed, 0 failed |
| Tier-zero corpus, threshold 2, encode check | 1,748 cases; 131,527 interpreter entries; 9,291 compilations; 0 failures; 967.67 s |
| Tier-zero corpus, threshold inf, encode check | 1,748 cases; 26,693,737 interpreter entries; 0 compilations; 0 failures; 114.40 s |

The CLI regression observes error types inside JavaScript; the existing CLI's
uncaught Wasm-exception reporter does not always print the exception's name.
No build was killed by the wrapper's 4 GiB limit; no memory-cap override or
incremental-directory deletion was necessary.

The final tree also merges main's linked-name initialization fix `6a993e8a`;
its library regression covers the first linked unit in every execution policy.
The static whole-program text bundler remains text-only; Wasm loading uses the
actual runtime module loader described above.

## Repository performance gate

The final release candidate (code at `67780285`, including main `6a993e8a`)
was compared with the preserved release binary built at initial main
`c5519b19`. Candidate SHA-256:
`b5cd9a33535dcb25e018587d541ec692c32a340d7c585e5953dd583748e0b38d`.
Reference SHA-256:
`0eb24be05228cc729a63c88e246ed3265e86b7c134405b5936b06054c466ac82`.
The gate exited zero with `--score-budget 0.05
--identical-score-budget 0.05 --compile-budget 0.15`; all other defaults were
retained. Every reported comparison follows (RSS units are KiB, compile time
is seconds). Runtime peak RSS is whole-process and reported only; the separate
RssAnon sample above is the private-memory comparison. Raw receipt:
`target/wasm-esm/gate.json`.

| Metric | Reference | Candidate | Change | Result |
| --- | ---: | ---: | ---: | --- |
| string-append.scaling | 4 | 3.995269 | -0.1183% | Pass |
| minimal.compile_seconds | 0.279617 | 0.271538 | -2.8893% | Pass |
| minimal.compile_instructions | 2,184,328,281 | 2,174,539,197 | -0.4482% | Pass |
| minimal.wasm_bytes | 1,042,231 | 1,042,270 | +0.0037% | Pass |
| minimal.compile_page_faults | 21,283 | 21,255 | -0.1316% | Pass |
| minimal.compile_peak_rss_kib | 115,716 | 117,108 | +1.2029% | Pass |
| raytrace.instructions | 860,211,613 | 860,017,695.5 | -0.0225% | Pass |
| raytrace.score | 6,740 | 6,694 | -0.6825% | Pass |
| raytrace.compile_seconds | 0.304468 | 0.308317 | +1.2642% | Pass |
| raytrace.compile_instructions | 2,825,037,441 | 2,805,395,212 | -0.6953% | Pass |
| raytrace.wasm_bytes | 1,588,530 | 1,588,569 | +0.0025% | Pass |
| raytrace.compile_page_faults | 19,536 | 19,568 | +0.1638% | Pass |
| raytrace.compile_peak_rss_kib | 108,428 | 109,568 | +1.0514% | Pass |
| raytrace.run_peak_rss_kib | 27,672 | 26,220 | -5.2472% | Pass |
| richards.instructions | 657,453,547 | 657,453,383 | -0.0000% | Pass |
| richards.score | 3,428 | 3,417 | -0.3209% | Pass |
| richards.compile_seconds | 0.304184 | 0.297522 | -2.1901% | Pass |
| richards.compile_instructions | 2,696,428,555 | 2,677,260,004 | -0.7109% | Pass |
| richards.wasm_bytes | 1,552,327 | 1,552,366 | +0.0025% | Pass |
| richards.compile_page_faults | 18,767 | 18,855 | +0.4689% | Pass |
| richards.compile_peak_rss_kib | 105,012 | 105,980 | +0.9218% | Pass |
| richards.run_peak_rss_kib | 24,676 | 24,960 | +1.1509% | Pass |
| navier-stokes.instructions | 1,603,197,783.5 | 1,603,206,163 | +0.0005% | Pass |
| navier-stokes.score | 7,325 | 7,486 | +2.1980% | Pass |
| navier-stokes.compile_seconds | 0.307124 | 0.316344 | +3.0020% | Pass |
| navier-stokes.compile_instructions | 2,724,667,238 | 2,705,304,729 | -0.7106% | Pass |
| navier-stokes.wasm_bytes | 1,552,974 | 1,553,014 | +0.0026% | Pass |
| navier-stokes.compile_page_faults | 18,823 | 18,818 | -0.0266% | Pass |
| navier-stokes.compile_peak_rss_kib | 105,192 | 105,724 | +0.5057% | Pass |
| navier-stokes.run_peak_rss_kib | 24,040 | 24,168 | +0.5324% | Pass |
| deltablue.instructions | 840,608,839 | 840,602,793 | -0.0007% | Pass |
| deltablue.score | 3,402 | 3,388 | -0.4115% | Pass |
| deltablue.compile_seconds | 0.308722 | 0.303399 | -1.7242% | Pass |
| deltablue.compile_instructions | 2,777,760,681 | 2,758,008,314 | -0.7111% | Pass |
| deltablue.wasm_bytes | 1,574,910 | 1,574,951 | +0.0026% | Pass |
| deltablue.compile_page_faults | 19,482 | 19,561 | +0.4055% | Pass |
| deltablue.compile_peak_rss_kib | 108,216 | 109,544 | +1.2272% | Pass |
| deltablue.run_peak_rss_kib | 28,780 | 27,412 | -4.7533% | Pass |
| splay.instructions | 643,455,851 | 643,471,368 | +0.0024% | Pass |
| splay.score | 7,048 | 7,277 | +3.2491% | Pass |
| splay.compile_seconds | 0.285236 | 0.281938 | -1.1562% | Pass |
| splay.compile_instructions | 2,590,524,857 | 2,571,590,929 | -0.7309% | Pass |
| splay.wasm_bytes | 1,114,213 | 1,114,252 | +0.0035% | Pass |
| splay.compile_page_faults | 18,045 | 18,194 | +0.8257% | Pass |
| splay.compile_peak_rss_kib | 103,808 | 105,248 | +1.3872% | Pass |
| splay.run_peak_rss_kib | 264,040 | 264,568 | +0.2000% | Pass |
| crypto.instructions | 772,965,125 | 772,984,668.5 | +0.0025% | Pass |
| crypto.score | 3,901 | 4,014 | +2.8967% | Pass |
| crypto.compile_seconds | 0.34176 | 0.344028 | +0.6636% | Pass |
| crypto.compile_instructions | 3,142,497,130 | 3,119,270,877 | -0.7391% | Pass |
| crypto.wasm_bytes | 1,686,456 | 1,686,495 | +0.0023% | Pass |
| crypto.compile_page_faults | 21,492 | 21,540 | +0.2233% | Pass |
| crypto.compile_peak_rss_kib | 115,788 | 116,548 | +0.6564% | Pass |
| crypto.run_peak_rss_kib | 25,828 | 26,988 | +4.4912% | Pass |
