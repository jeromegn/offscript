# Strict arrow deletion and function metadata

## Change

Arrow translation computes `Function.strict` from the arrow's own body directive and inherited strictness. The previous post-translation call to `fs_set_function_execution_context` also rewrote that bit from the enclosing runtime context, so an explicit strict arrow created in sloppy code became sloppy. Ordinary strict functions were unaffected.

The fix changes only the regular and async arrow translator call sites to `fs_set_function_home_object`. This preserves the already-computed strict bit while still installing the lexical `[[HomeObject]]` needed by `super`. The shared execution-context helper remains unchanged for other generated functions.

`tests/strict_arrow_delete.rs` covers sloppy and explicit/inherited strict arrows, strict ordinary-function control, strict async arrows, a strict arrow created by a class method and capturing `super`, a strict arrow created after a generator resumes, and deletion of a non-configurable mapped argument.

## Focused verification

All focused suites passed in the capped build scope `run-p518443-i13053854.scope` (2 GiB memory, no swap):

- `strict_arrow_delete`: 1/1
- `delete_super_property`: 4/4
- `derived_super`: 18/18
- `generator_suspension`: 2/2
- `generator_invocation_this`: 1/1
- `generator_return_throw`: 7/7
- `generator_nested_try_throw`: 1/1
- `async_await_intrinsics`: 3/3

The frozen CLI is `/data/offscript-strict-arrow-delete-5951b13-cli/offscript`, SHA-256 `2346387fcfbca6678e67e87db2987c6b53986aaa9e85b6232af740666f2cfa06`.

## Matched Test262 results

Both candidate runs used pinned Test262 revision `d53ebc8b1931d9f1541e43d59650776e4b766248`, one worker, batch size 32, timeout 90 seconds, and the Wasmtime cache. Reports and raw results are under `/data/offscript-strict-arrow-delete-test262-matched-candidate/` and `/data/offscript-strict-arrow-delete-test262-fixed559-candidate/`.

| Selection | Prior candidate | Strict-arrow candidate | Key/status changes |
| --- | ---: | ---: | --- |
| Mapped/unmapped arguments and yield: 174 variants | 170 pass, 1 runtime failure, 3 unsupported compiler | 171 pass, 3 unsupported compiler | `language/arguments-object/mapped/nonconfigurable-descriptors-define-failure.js`, sloppy: runtime failure → pass |
| Fixed sample: 559 variants | 462 pass, 48 unsupported compiler, 28 runtime failure, 19 harness blocked, 2 syntax rejected | Same counts | None; all 559 keys and statuses match |

The matched reports used the same seed and selection as the prior results. Exact reports: prior cohort `/data/offscript-mapped-arguments-lazy-c135394-retention-matched-candidate/report.json`; new cohort `/data/offscript-strict-arrow-delete-test262-matched-candidate/report.json`; prior fixed sample `/data/offscript-mapped-arguments-lazy-c135394-retention-fixed559-candidate/report.json`; new fixed sample `/data/offscript-strict-arrow-delete-test262-fixed559-candidate/report.json`.

Remaining unsupported/compiler, runtime-failure, syntax-rejected, and harness-blocked results are unchanged in the fixed sample. The three unsupported compiler variants in the focused cohort also remain unchanged. The fix is narrowly scoped to strictness preservation in arrow setup; it does not address those unrelated limitations.

## Cost

The change replaces an existing arrow-creation helper call with a home-object-only helper. It adds no allocations or per-operation data structures. No separate runtime or memory benchmark was run for this small metadata change.
