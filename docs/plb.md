# PLB lane handoff

Deliverable: binarytrees baseline only; branch `agent/plb`, based on merged
`test262/trunk` at `6d38b8d1`. Tooling/docs only; no engine changes or builds.
See [method and results](plb-comparison.md).

- `scripts/plb-compare.py`: checksummed tools, output-checked runner, report;
  defaults to binarytrees, five interleaved repetitions, 300-second timeout.
  Records spawnrss wall/RSS/user/sys/faults and uptime/load for every sample set.
  Keeps failures and timeouts separate from scores; preserves previous partial
  `target/plb/results.json` by defaulting to `target/plb/binarytrees.json`.
- Ran inputs 15/18 on all 11 requested paths plus a separately labelled native
  annotation experiment. 120 attempts: 100 correct, 20 compilation failures;
  zero wrong answers/timeouts. Deno/Node passed fixtures 6/10; large outputs
  agreed with both references and independent closed-form node counts.
- Probe: `/data/ferro-agents/probes/ferroscript-main-6d38b8d1`; locked CPU 15.
  Load 51–74 makes wall comparisons noisy. Ferro JS at 18: 6.287 s wall,
  267.7 MiB RSS, 6.249 s CPU; Node 1.681 s, QuickJS-NG 15.857 s, V8-jitless
  3.659 s. Normalization median errors 29–71%; do not claim site predictions.
- Native: main lacks `: void`; adding only that reaches unsupported `any`.
  Recursive nullable records and wider expression support remain blockers.
- Important follow-up: default linked `run --mode js` collects but drops hints
  before `compile_program_cached` (`src/cli/mod.rs:559`). Hint/no-hint instruction
  medians differ by 0.000019%; TS/JS by 0.0435%. Route hint plumbing to an engine
  lane; do not infer a hint effect from these noisy wall times.
- Three cold-script perf-stat repetitions per Ferro JS path, input 18; unthrottled
  instruction profiles: dispatch ~25–27%, property operations ~27%, object
  creation ~14%, host GC ~8%. 68.3 million nodes created; prioritize recurring
  scalar recursive-call dispatch and two-field object construction/store costs.
- Harness costs: source adapters run outside timing; normalization streams to
  disk after timing; shared runtime is primed and benchmark units cleared per
  call. Raw samples/sources/profile data remain bounded scratch under target/plb.

Validation: nine focused Python harness tests and `scripts/agents.py check
--path .`; all counted/profiled outputs checked. No Test262 directories apply;
no runtime changes, checkpoint gates or unrelated benchmarks were run.

Next: rerun this one-command baseline on a quiet machine before absolute claims.
Then address the other 17 problems listed in plb-comparison.md. HTTP, filesystem
plus MD5/remote imports, and worker_threads need explicit unsupported rows;
several pinned problems have no TS/JS source. No Node/Deno engine API additions.
