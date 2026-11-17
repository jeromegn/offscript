# Field-run cache ownership across realms

The Browser two-realm regression reproduces the reported `out of bounds array
access` in `fs_field_cache` before the fix, without any browser or DOM. Twenty-four
constructor sites run in the first realm; the second realm's first site uses the
shared count against its fresh sixteen-entry table. This is independent of native
compilation. The integrator's table/count ownership hypothesis is confirmed.

`fs_field_caches` is now agent-wide, matching `fs_field_cache_count` and the
one-based indices in bytecode cells in the agent's linear memory. The installed
cache path is unchanged. The cold recording path caps the table at 4,096 records;
later sites permanently use their ordinary stores. This retains at most 4,096
records, 4,096 table references and 262,144 slot words (64 per record). Shapes
already have separate agent-wide budgets (32,768 transitions and 262,144 metadata
words). A record contains only shape references, integer slot arrays, a numeric
prototype identity, an epoch and a miss count. It cannot keep a prototype, object,
closure, scope or realm alive.

Shape reference identity describes a structural layout; it does not identify a
realm. Prototype identities come from the agent-wide, non-reused collection
identity allocator. The agent-wide watch epoch invalidates a proof whenever a
watched prototype chain changes; overflow disables recording. Thus a cache hit
requires both the exact initial shape and the exact watched prototype chain.
Sharing the table preserves this existing proof.

The new Browser regressions pass in interpreter-only and threshold-two managed
background modes, in both realm orders. They cover more than sixteen new sites,
returning to recorded sites, the same cell in both realms, and exhaustion of the
record budget. The pre-fix receipt is
`target/field-cache-realms/logs/repro-before.log`; the post-fix focused run passed
both tests in 2.50 seconds (excluding compilation).

The fix was committed first; the following sections record the subsequent
survey and validation.

## Additional reproduced ownership defects

Enumerating `classify`'s output, then following the users of the tables, found
four more defects. All four new two-realm tests fail before these corrections
and pass afterwards (`audit-before.log`, `audit-after-clean.log`; 3.66 seconds
for the four tests with a shared runtime, excluding compilation).

* Regexp: `fs_regex_held_refs` and `fs_regex_held_ints` described four buffers
  in agent-wide regexp memory but were banked per realm. Realm B could replace
  a buffer, after which A accepted its saved descriptor and matched B's bytes.
  The regression proves a silently wrong match. Share both descriptor arrays,
  matching the existing buffer indices, clock and sparse-buffer state. This also
  bounds retention to four buffers' descriptors for the agent, rather than four
  per realm.
* Typed-array length: the per-realm pinned prototype/shape/accessor used the
  agent-wide `fs_typedarray_length_index`. Moving `length` later in B's prototype
  before pinning it made A index beyond its values array. Bank this index with
  its pin. The regression reproduces that second out-of-bounds trap.
* Date: the host time zone is per Store; its three offset-period arrays were
  per realm while the replacement index and zone-change invalidation were
  agent-wide. A zone change in B left A's cache stale. Share the three arrays
  with the host service (eight periods total). The regression checks both
  directions between UTC and America/New_York.
* AbortSignal: the per-realm watch registry was indexed by Store-wide weak
  notifications and IDs. A notification drained in B could not find A's watch.
  Share the registry; its private map now has a null prototype so that it
  does not retain the realm that first created it. The regression checks
  shared identity, abort propagation, and collection/draining of dead watches
  in another realm.

## Could the field-cache mismatch silently install a wrong shape?

Not by the reported ownership mismatch alone. A cache gets the next monotonically
increasing agent count; that count is never reset. Different realms' old arrays
therefore had populated entries at disjoint indices. A foreign cell selected an
empty entry or an out-of-bounds entry, not another realm's populated entry.
The first sixteen-entry allocation in the second realm explains the reported trap.

The constructor guards themselves are **not** a general defence against a wrong
site index: two sites can share an initial shape and prototype while assigning
different field names. `fs_ctor_install` does not check those names or compare
its values length with the cached final shape; `fs_ctor_install_at` additionally
trusts cached slot positions. Arbitrary wrong-site reuse could therefore be
wrong. The fix preserves unique site ownership instead of weakening that proof.

The audit's regexp failure *is* a demonstrated silent correctness error across
realms. Earlier multi-realm benchmark results should be rerun after this fix;
we cannot describe all earlier results as merely interrupted. No browser API,
compilation-mode or installation-order change is needed.

## Cheap checks and retention

`realm_cache_metadata_ownership_pairs` checks the ownership of unchecked
indices and their backing tables directly (including the previously repaired
job ring and weak-slot pool). It uses the actual classification, not duplicated
classification rules. It is part of the ordinary library target.

`realm_cache_constructor_corpus_twice` replays five existing scripts through the
Browser runtime and interpreter: constructor-fields-derived, class-field-runs,
class-construction-sites, shape-constructor-stores, and enumeration-shape-cache.
Each gets its own Store, runs first in its initial realm, then runs the **same
linked unit** in a child realm. Twenty-four tiny constructors prime the cache
before each script. Output is checked against the existing Node receipts;
class-construction-sites now also has Node's exact stdout. The fixture captures
native console output through the existing WASI writer, with no JS logging
wrapper. This check takes 2.25 seconds with the shared runtime compiled; the
complete focused realm set took 9.29 seconds (25 passed, three diagnostic probes
ignored). It would have caught this mismatch without a DOM or tier-up worker.

`realm_cache_field_shapes_do_not_retain_realms` creates, exercises and releases
three children under RootScopes, collecting after each. Exactly the parent Realm
survives despite the retained field-cache records. The exhausted-cache test
measures **180,240 live GC bytes** for 4,096 records and the table, without slot
arrays. With all 4,096 records holding the maximum 64-slot array (272 bytes each),
the original bound was **1,294,352 bytes (1.235 MiB)**. The later
[realm-retention repair](realm-retention.md) adds scalar source-site identity and
reuses records across linked copies, raising the bound to **1,327,120 bytes**,
excluding structural shapes already
covered by the existing shape budget and the existing eight-byte bytecode cells.
Old growth arrays become garbage, rather than retained capacity. Allocation is
still on first recording only; the installed hit/miss path is unchanged.

The Date cache now has three eight-entry numeric arrays per agent, and regexp
has two descriptor arrays for four subject buffers per agent. These do not
reference realms. Existing regexp buffer/string bounds and replacement rules
are unchanged. Abort watches are live weak-notification bookkeeping, not an
immortal cache: draining collected keys removes their cells, and the registry
is dropped when empty. Its null prototype avoids an additional realm root.

## Mechanical ownership survey

I enumerated mutable globals from `classify`, rather than choosing names from
the source: 457 in `jawsm::wasm::generate_module()`, and 851 distinct names in
the installed Browser runtime inventories (default and Abort/Event-enabled),
924 in their union. Four hundred Browser names are generated `NewSite` records.
The debug output includes each name, type and actual owner; receipts are
`target/field-cache-realms/{inventory,runtime-inventory}.tsv`. Reproduce with
`FERROSCRIPT_REALMS_DEBUG=1` and the classification/focused realm tests. The
additional installed-runtime inventory is test-only. I followed each table's
read/write users and numeric/linear/host indexing state. Intrinsic object and
function roots without indexing state are excluded from the following table;
records with their counters/slots *inside the same GC record* are called out.
The old agent allow-list had four obsolete regexp-subject names, which did not
protect the current `held_*` globals; these and an obsolete shape-table name
are removed.

`A` means agent-wide; `R` means realm-banked. A cross-owner *validated hint* can
be sound: the bounds, key/identity and lifetime checks must precede its use.
There were no remaining unchecked agent-table/per-realm-number mismatches in
the enumerated paths after these fixes.

| Table / cache storage | Index, count, epoch or external state | Finding |
| --- | --- | --- |
| `fs_field_caches` | A count and linear bytecode index/state cells | **R→A**, bounded as above. |
| `fs_regex_held_refs`, `fs_regex_held_ints` | A regexp memory's four buffers; clock, sparse slot, subject slot/base | **R→A**; confirmed wrong-match regression. |
| `fs_date_period_{starts,ends,offsets}` | A next slot, host zone, reset operation | **R→A**; confirmed stale-zone regression. |
| `fs_typedarray_length_{map,shape,cell,accessor,pinned_getter}` | Previously A unchecked `length_index` | Keep pins R; **index A→R**. Confirmed bounds regression. `off` only gates full validation; name-filter bits describe the agent's immutable `length` key. |
| `fs_web_abort_registry` | A sentinel notification kind -2, serial, pending count | **R→A**, private null-prototype map; confirmed missing-registry regression and dead-watch drain. |
| `fs_jobs` | A head/count/mask and job-owner IDs | Already A after the previous audit. |
| `symbols`, `thenables`, `pollables` | Counts/slots inside their GC records or fixed polling slots | A storage and agent host/queue state. |
| `fs_weak_generations`, `fs_weak_free` | A slot/free counts, weak epoch, host weak-key table | Already A. |
| `fs_property_shape_hints` | A shape IDs/count/word budget | Already A, shapes are structural and IDs never reused. |
| `fs_holder_refs` | A holder IDs in read cells, watch epoch | Already A after the previous audit. |
| `fs_global_slot_table` | R slot count/filter and R global scope | Matched R. |
| `fs_global_property_table`, `fs_global_property_map` | R property hints | Matched R. |
| `fs_global_read_properties` | A linear read records and read epoch | Now A and disposable at GC; clearing Property slots advances the epoch. Every hit requires the epoch; realm switches also increment it. Fixed 512-entry hash slots, not allocated IDs. See [retention repair](realm-retention.md). |
| `fs_regexp_pinned_{cells,values,getters,indices}` and `fs_regexp_symbol_*` | R index arrays; A protector flags | Fixed-size pins, all indices stored with the pin arrays. Flags merely enable validation, which checks bounds and exact cell/value/getter identities. |
| `fs_regexp_constructor_cell` | A constructor-index hint | Bounds and exact pinned-cell identity checked before use; mismatch is a miss. |
| `fs_promise_{constructor,then,species}_cell` and species entry/accessor/getter | A index hints and protector flag | Bounds and exact pinned-cell/entry/function identities checked before use. No unchecked slot access. |
| `fs_array_iteration_pins`, `fs_array_species_pins`, `fs_typedarray_species_pins` | Slot indices/expected values inside each R pin record; A `off` flags | Slot and owner metadata share a record. `off` only gates the proof and fallback; it is not an index. |
| `fs_array_return_checked` | A watch epoch | Validates both epoch and the exact current intrinsic prototype. |
| Intrinsic array prototypes | A `fs_array_indexed_prototype_clean` | Conservative agent-wide invalidation: once false it never becomes true again, including when a child is created. No table indexing. |
| `fs_console_object`, `fs_console_log` | A log-index hint | Bounds, key and live intrinsic function checked; dictionary tombstones use `fs_live_entry`. Miss searches again. |
| `fs_console_counts`, `fs_console_times` | Keys/counters inside each R collection | No external numeric index; console indentation is separate execution state. |
| `fs_shape_names` | A immutable shape ID and total name budget | R table has a bounds check and grows to include the shape ID. The shared budget is a conservative total quota, not a count/index into an R array. No stale value or bounds error. |
| `fs_literal_shapes` | A literal-data offset hashed to 256 fixed slots | R cache validates the candidate against the requested names/layout. No allocated external index. |
| `fs_literal_strings`, `fs_literal_keys` | Fixed hash slots and A literal/name offsets | Both arrays R and created together; key validation on every hit. |
| `fs_name_lookup_strings`, `fs_name_lookup_offsets` | A canonical name offsets, fixed 1,024 hash slots | Both arrays R and created together; exact offset/content validation. |
| `fs_typeof_names` | Fixed type-code enumeration | R array; no mutable external count. |
| `fs_flatten_nodes`, `fs_flatten_offsets` | Local stack top; fixed 64-entry traversal stack | Both arrays R; no JS callback/realm switch during flattening. |
| Iterator-result, regexp-match, codec-result shape caches | Agent shape identity; fixed result keys | R scalar shape references, no allocated index. |
| `fs_templates` | Agent Parse Node keys in bytecode/unit cells | Intentional R identity map. Map indices/count/free state are inside `TemplateMap`; cells hold keys, **not R table indices**. |
| `fs_template_first_caches`, generated template-site globals | A first-realm mode and native marker serial | First-realm fast entries cleared before a second realm exists; writes thereafter disabled. |
| Generated regexp-site caches | A function/code source sites | A immutable regexp records; each evaluation creates its realm's fresh JS object. |
| Generated `fs_new_site_module_*` | Constructor identity, shape, scope and slots inside each A disposable `NewSite` | Exact live-constructor guard; GC clears the root. No copies in dormant realm banks. See [retention repair](realm-retention.md). |
| `fs_js_intrinsics` | Constructor/prototype pairs; initialization-ready flag | R registry grows from its own array length; lookup scans that length. The A ready flag gates identity caching and is cleared during child installation, not used as an array index. |
| `fs_finalization_poll` / its closed-over registry tables | Host weak notifications | **Partitioned by realm**: notification kind is `1 + (fs_realm_tag >> 8)`. Unlike Abort's kind -2, another realm's poll cannot consume these IDs. |
| Indexed `fs_lazy_bodies` | A lazy IDs, code/strict bits, host lazy registry | A indexed publication. Non-indexed fallback stores live Functions and intentionally stays R. |
| Tier0 registers/creators, function/scalar-entry tables | A directory/count/top, bytecode IDs and host registries | Wasm tables are not banked globals: storage and indices are all A. Popped windows cleared. |
| Tier0 eval/completion/tail registers | A activation/record PCs | R transient references, not table storage. Eval saves/restores its references in Wasm locals, and activation chains use the A register table. Tail-self calls stay in the same function/realm. |
| `fs_json_*` buffers, stacks, name/shape/key-list caches | A positions/counts/epochs, linear parse/stringify frames | All A by prefix; no index ownership split. |
| `fs_temporal_prototypes` | Fixed intrinsic kind; host Temporal handle/message slots | R intrinsic array; kind fixed by generated operation, host slots are separate A boundary-message positions. |
| WebAssembly class/prototype/realm-state arrays | Fixed class indices; agent host object handles | R intrinsics; no allocated host ID indexes these arrays. Brands, weak object/function caches and clone brand are A. Host handles index A host registries. |
| Web streams constructors/prototypes/dispatch | Compiled class/operation enums; `fs_web_streams_count` | R arrays. Count is the same generated constant in every realm; registration is private engine initialization. No per-realm allocated ID. |
| Web crypto, compression dispatch/classes; form strings; Blob store/methods | Fixed generated operation slots or counters inside R GC records | R storage and immutable enum indices/internal counters. No external allocated index. |
| Web messaging/global-handler/task queues | Heads/tails/spares in R references or GC records | No independent numeric queue head/count. Agent error-reporting flag is a recursion guard, not an index. |
| `fs_web_timer_registry` | A serial/nesting and host timer IDs | Already A; per-realm `timer_functions` contains fixed intrinsic wrapper slots, not registered timer entries. |
| `fs_web_fetch_watch_map` and brands | A serial and host notification kind -3 | Already A; cleanup code locates live cells by their global IDs. |
| Shared-buffer detached sentinels | State inside each R `ArrayBufferRecord`; A shared-memory IDs | Sentinel records do not index a separate table. Shared-memory handles index the agent host registry. |
| Browser bridge buffers/root handles | A pointer/capacity, host roots | Linear memory and host-side root registry A. No R reference backing table. |
| Dynamic/module state and name pool | A code/name namespaces and host registries | Code/name tables A; evaluated module cache is explicitly keyed by realm. R pending-module key is a transient value, not a global array index. |
| Realm bank itself | A realm tag/count; R environment counters and references | One record owns each bank; count allocates identities, not an index into an R array. |

For the reverse direction, the only realm numeric fields in the base runtime
are global lexical filter, global slot count, global property hints and now
typed-array length index (plus the optional Browser policy gate). Their backing
scope/tables/pins are R. Agent linear read cells that consult them either carry
the global-read epoch invalidated by switches, or a checked live shape and
prototype identity. None uses a realm-local allocated number to index an
agent-global allocation table.

## Separate first-realm replay discrepancy

**Resolved:** see [Fresh linked-script name index](browser-ctor-fields.md). The
fixture exposed an independent engine name-index initialization bug; this case
now joins the default two-realm replay. The observations below describe the
original pre-fix investigation.

While expanding the replay, `constructor-fields.js` produced incorrect Color
values in the Browser lazy-script-unit fixture **before the first realm switch**.
I repeated that experiment after restoring the unchanged c5519b19 runtime
implementation (the entire JAWSM runtime file and the original ownership lists):
the same discrepancy remains. The baseline CLI interpreter, with the same
24-constructor prefix, prints the expected values. This is an unminimized
embedding-path discrepancy, not evidence of another realm-table mismatch, and
is outside this fix. The five other replay cases pass with exact output.

Reproduce the fixture on this branch with
`FERROSCRIPT_REALM_CORPUS_CASES=constructor-fields scripts/agent-cargo.sh test --lib -- realm_cache_constructor_corpus_twice --nocapture`.
Baseline evidence is `target/field-cache-realms/logs/color-browser-baseline.log`
and `color-baseline.log`. The former shows empty Color field values where the
Node receipt expects numbers, and an inherited non-writable `green` property
being shadowed; it does not trap. A separate follow-up should minimize the
lazy-script-unit versus CLI difference.

## Cost model and tradeoff

The field table/count split was introduced with interpreter constructor field
runs (`a5cfa05d`). On a recorded run this change adds no operation, lookup,
allocation or host crossing. Only first recording checks the allocation budget.
Once the budget is full, the existing give-up state rewrites that site's check
and record bytecodes to ordinary jumps; the new regression verifies ordinary
stores still work after exhaustion. Records, including blank records from failed
proofs, remain until Store destruction and are never reused for a different
site. This avoids adding an eviction generation check to the hot path.

The seven newly shared reference globals remove banked fields; only the typed
length pin adds a banked integer. Single-realm code acquires no realm lookup.
Date and regexp tables now have one copy per agent; the Abort registry remains
lazy and releases its cells as notifications drain. The principal retention
tradeoff is the explicitly bounded field-record pool, not dead realm objects.

## Required checks

All commands ran sequentially in foreground scopes with `MemoryMax=24G`,
`MemorySwapMax=0`, timeouts and logs under `target/field-cache-realms/logs`.
No Test262 run was made.

| Check | Result |
| --- | --- |
| `scripts/agent-cargo.sh test --test js_regressions` | 873 passed, zero failed. |
| `scripts/agent-cargo.sh test --lib` | 602 passed, zero failed, 32 intentionally ignored; 296.79 s test time. |
| `scripts/agent-cargo.sh test --test cli` | 27 passed, zero failed. |
| Interpreter corpus, threshold 2, `FERROSCRIPT_CHECK_ENCODE=1` | 1,746 cases, zero failures; 131,515 interpreter entries, 9,296 native compilations; 542.01 s. |
| Interpreter corpus, threshold inf, `FERROSCRIPT_CHECK_ENCODE=1` | 1,746 cases, zero failures; 26,693,659 interpreter entries, zero native compilations; 115.27 s. |
| `python3 scripts/agents.py check --path .` | Passed. |
| Performance gate against the preserved c5519b19 binary | 54/54 comparisons passed; 285.3 s. |
| Threshold-two reproduction after strengthening its native-install assertion | Passed; explicitly installed native code, 2.62 s. |

The gate's Zoo instruction changes range from -0.0130% to +0.0036%.
Output grows by 39–41 bytes (the largest relative growth is the minimal
program's 0.0038%). Compile CPU changes range from -0.8% to +0.3%; Zoo scores
range from -1.9% to -0.1%, within the requested limits. Gate compilation peak
RSS is 1.2–3.6% higher; that metric includes file-backed pages and is not an
anonymous-memory measurement. The cache's live GC memory is measured separately
above; it is a live-graph bound, not a bound on allocator high-water capacity
or whole-process RssAnon.

## Construction instruction measurements

Both binaries use the same `agent-cargo.sh` test262 **build profile** (not the
Test262 suite). Baseline is c5519b19; candidate source is 07ff1ade. Runs use
core 3, five alternating repetitions after two discarded cache-warming runs,
separate 0700 caches per workload/mode/binary, and 8 GiB scopes with timeouts.
The table subtracts each binary's setup-only `.0.js` median from its `.n.js`
median. Digests match before and after in every mode. Tiered mode is
deterministic; interpreter-only uses threshold inf. The latter disables call
feedback, but **field-run opcodes and their property caches remain active**:
this measures the field-cache fix, not call-feedback recording overhead.

Primary counts below are billions of user-space instructions. Cycle changes
are secondary; this is a shared host. The 1/5/15-minute load averages were
5.89/5.61/9.86 at the start and 2.79/3.91/8.14 at the end; no quiet period was
awaited. Raw runs, hashes, loads, cycles and commands are retained in
`target/field-cache-realms/*-baseline-candidate.json`.

| Workload | Mode | Before B instructions | After B instructions | Instruction change | Cycle change |
| --- | --- | ---: | ---: | ---: | ---: |
| app-objects | interpreter | 20.183007 | 20.183017 | +0.000049% | -0.77% |
| app-classes | interpreter | 23.587247 | 23.587257 | +0.000046% | +0.31% |
| zoo-richards | interpreter | 26.802628 | 26.802643 | +0.000056% | -0.38% |
| zoo-deltablue | interpreter | 32.744213 | 32.744185 | -0.000087% | -0.21% |
| zoo-raytrace | interpreter | 25.893129 | 25.893152 | +0.000091% | +0.69% |
| app-objects | tiered | 9.992725 | 9.992740 | +0.000144% | +1.45% |
| app-classes | tiered | 9.816786 | 9.816783 | -0.000029% | +1.79% |
| zoo-richards | tiered | 7.662858 | 7.662852 | -0.000080% | -1.88% |
| zoo-deltablue | tiered | 9.802698 | 9.802700 | +0.000022% | +0.34% |
| zoo-raytrace | tiered | 7.167980 | 7.167995 | +0.000211% | -1.04% |
| app-objects | native | 9.779016 | 9.779021 | +0.000052% | +0.23% |
| app-classes | native | 9.592324 | 9.592338 | +0.000139% | -0.90% |
| zoo-richards | native | 7.350503 | 7.350521 | +0.000235% | +0.41% |
| zoo-deltablue | native | 9.747476 | 9.747479 | +0.000035% | -0.14% |
| zoo-raytrace | native | 6.950294 | 6.950296 | +0.000020% | -0.79% |

Warm page, nine alternating whole-process repetitions after warming:
**140.777183 M → 140.766894 M instructions (-0.0073%)**;
cycles 61.017 M → 61.198 M (+0.30%).

There is no material single-realm instruction regression: all construction
changes are within 0.00024%, and page startup/execution improves by 0.0073%.
The correctness fixes are worth landing. The browser must rerun the complete
sequence to confirm the original initialization now proceeds and to regenerate
results affected by the independently reproduced regexp defect.
