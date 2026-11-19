# A generated template missed an own property

A linked Browser page reproduced `ReferenceError: completed` at a promotion threshold of 3,000. The first call of the regenerated template failed on the fourth visit. Immediately before the call, the object had an own descriptor with value `false`, its computed property read returned `false`, and the `in` check succeeded. Enumerating the object after the exception returned `sequence,id,priority,completed,title`. Changing the first expression in the template to read `title` moved the exception to `title`.

In the embedder capture, document 29946 loaded at 16:46:03.606182. Its first of 100 `ReferenceError: completed` messages was at 16:46:03.687684. The two reported Function constructions preceded the load. The log records cached installations but does not identify the machine code of the throwing frame. The engine reproduction establishes a cause with the same symptoms.

## What the compiled function did

The first visit’s worker emitted a faulty native body. The compiler lowers an identifier to an ordinary scope operation, then rewrites operations inside a `with` body to operations that consult its object environment. For example, `fs_with_get_variable` checks the object's property chain and `Symbol.unscopables` and can continue into outer scopes. The rewrite recognized a name supplied by `i32.const`. A portable batch can instead load the address from an immutable `fs_unit_data_*` import. The rewrite silently skipped these names.

The unfixed template's Wasm entered the correct object scope and then executed this sequence inside it (one instruction per line).

```wat
local.get $scope
global.get $fs_unit_data_2293768
call $get_variable
```

In the same body a fixed-address parameter name emitted `call $fs_with_get_variable`. A correct canonical address passed to `get_variable` still skips the object environment. This explains why swapping the order of the expressions swapped the error, and why a native copy helper could produce the right object before the template failed. Replaying the compiled template made the defect visible on its first call. A call inside an already-running interpreted activation still finishes there.

The fix in `vendor/jawsm/src/object_environments.rs` uses the compiler identity of the name operand for both the recognition of a binding operation and the collection of a nested function's own declarations. Rewritten instructions keep the original operand, including the immutable import. This covers reads, writes, reference operations, calls, deletion and `typeof`. The linker continues to supply the destination Store's canonical address. The change adds no per-site record, runtime branch or link-time scan. The manual history key includes the build identity, which covers the translator's source. Updating the engine starts a new cache generation.

## Separating the suspects

- **Namespace order and scope.** The Rust test `replay_generated_with_in_a_new_namespace` trains two different Function bodies with different parameter lists. It removes the test Store's shortcut for reusing an already-linked Function entry, keeps both original closures live, and constructs both again in reverse order. It requires two actual replay installations at new bases before calling them. It checks both old and new closures, object-first and global resolution, a missing name under `typeof`, an inherited property, `Symbol.unscopables`, and a required `ReferenceError` after deletion.
- **Copy, layout and prototype state.** The Browser fixture varies source and destination field order, inherited defaults, dictionary receivers, own shadows and the presence of a global between visits. The descriptor, computed read and membership probes all preceded the faulty read. The fix changes only which scope helper receives a name. In `realms::classify`, layout transitions and their numeric identities, the watch epoch and indexed lazy-body directory are Store-wide. Ordered shape-name snapshots and ordinary global bindings are realm-owned. The shape filter is immutable and includes its parent's bits and the newly added name. The enumerated string hint is checked against the current receiver's slot and key. The failing call never reached that object's property lookup for the first template identifier.
- **Training and replay.** In the original threshold-3,000 reproduction, all three first-visit worker tickets were cancelled for that page. The compiles still published to the shared history. The next two pages replayed script helpers and rendered correctly. The fourth page also replayed the generated template at a new namespace base and failed. With batch caching disabled, the unfixed engine passed 32 visits of the same churn and worker-delay sequence. An earlier run of 2,048 visits with very little generated-source churn also passed. In that run the Store mostly reused its already-linked generated entries. Replacing the child realm alone did not establish that a generated batch had been relinked.
- **Independent promotion controls.** On the unfixed engine, keeping the classic page interpreted while allowing Function bodies to promote at 3,000 reproduced the failure on visit four. The only installation in that run was the generated template. The opposite configuration (page threshold 3,000, generated threshold `inf`) passed 32 visits, including 62 cached installations of classic-script bodies. The fixed template's Wasm uses the same `global.get $fs_unit_data_2293768` followed by `call $fs_with_get_variable`.

## Threshold and worker experiments

Each row used one Store for the entire run. The last two columns count successfully installed history offers for classic scripts and for Function bodies, respectively. A worker compiling after cancellation can contribute to these columns on a subsequent visit.

| Threshold | First phase | Worker delay, ms | Correct visits | Script replays | Generated replays |
| ---: | ---: | --- | ---: | ---: | ---: |
| 1,000 | 3 | 0, 45, 5, 80 | 64 | 124 | 18 |
| 2,500 | 3 | 0, 45, 5, 80 | 64 | 124 | 18 |
| 2,999 | 6 | 0 | 64 | 126 | 18 |
| 3,000 | 0 | 0, 45, 5, 80 | 2,048 | 4,094 | 589 |
| 3,001 | 3 | 0, 45, 5, 80 | 64 | 124 | 18 |
| 3,500 | 3 | 0, 45, 5, 80 | 64 | 124 | 18 |
| 10,000 | 3 | 0, 45, 5, 80 | 64 | 62 | 0 |

The 3,000 run checked 204,800 renders and the between-visit release call reclaimed 10,238 ordinary script instances in aggregate. At 1,000 through 3,500 the worker compiled the for-in copy helper, the model constructor and the generated main template. At 10,000 only the copy helper crossed in this schedule. The template was called 3,350 or 3,950 extra times in a training phase, and the model constructor up to 6,500. The copy helper also accumulates loop heat. Starting at phase 6 promoted the copy and constructor on visit one and first dispatched the template on visit three. At other starting phases a fresh worker result sometimes installed before teardown. These are counts for the model. The capture supplies neither call counts nor exact tier attribution for the template.

## Running the Browser model

```sh
FERROSCRIPT_AGENT_BUILD_MEMORY_MAX=20G timeout --foreground 1200 scripts/agent-cargo.sh build --example visit_tiers
FERROSCRIPT_TIER_STATS=1 FERROSCRIPT_EVAL_TIER_THRESHOLD=3000 \
  timeout --foreground 600 target/test262/examples/visit_tiers --replay-stress 3000 2048 0,45,5,80 72 0
```

The positional arguments give the page threshold, visits, cyclic worker delays in milliseconds, generated filler programs per visit and starting phase. The environment sets the dynamic-code threshold separately. Each visit gets a fresh child realm in one epoch-enabled Store, one shared history and one compiler thread. The filler rotates among eight sets, so actual dynamic-unit maintenance runs and the two interesting namespaces appear in different orders. A collection runs between setup and render. The host restores the parent, drops the child handles, cancels outstanding tickets, collects again, releases unused script units, then consumes late completions. The installer must reject each cancelled ticket. Each render checks 100 individual results, both templates and an independently computed per-phase digest. The examples record individual offers and installs. With `FERROSCRIPT_TIER_STATS=1` the installer also logs the namespace base and whether it is generated.

## Embedder action

Update to the fixed build and keep the existing checkpoint and history calls. On the affected build, restart with `FERROSCRIPT_EVAL_TIER_THRESHOLD=inf` to keep generated templates interpreted while ordinary page helpers can still promote. For a comparison with batch reuse and the portable manual compilation path disabled, use `FERROSCRIPT_TIER_CACHE=0`. The unfixed model passed 64 visits with both settings. A process restart discards installed bodies.

## Landing checks

The library suite passed 723 tests and the CLI passed 29. Both linked corpus runs passed 1,846 cases with encoding checks enabled. Threshold 2 recorded 133,026 interpreted entries and 9,922 compilations. Threshold `inf` recorded 26,844,713 entries and zero compilations. The protected-path check passed, and the performance gate passed all 54 comparisons against `main-d7e54c62-ferroscript`.

The initial whole-module JavaScript run passed 922 cases and failed the new fixture because that harness has no dynamic Function compiler. The fixture now uses an equivalent source function in that harness. Its targeted rerun passed and Node matched the checked-in output. Every Browser model visit takes the dynamic Function path, including the repeat of the entire threshold matrix on the final fixture.
