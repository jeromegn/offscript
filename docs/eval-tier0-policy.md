# Interpreter-first dynamic code (opt-in)

`ferroscript run --eval-tier0 script.js`, or `FERROSCRIPT_EVAL_TIER0=1`,
selects tier 0 for supported direct/indirect eval and Function,
GeneratorFunction, AsyncFunction and AsyncGeneratorFunction units. Ordinary
scripts retain their existing eager compilation policy. Defaults are unchanged.
`set_eval_tier0()` selects this process policy for future embedding Stores.

The existing dynamic compiler, scope and source-descriptor protocol handles
these units. Unsupported interpreter bodies retain their native fallback.
Unindexed runtime configurations retain their native path. The flag also
permits the existing bounded, data-only indirect-eval expression cache.
No eval text is put into a new cache or copied by policy selection.

The default dynamic threshold is 1000; `FERROSCRIPT_TIER_THRESHOLD=2`, `inf`
or `0` selects an early promotion, interpretation only or eager compilation.
An already tiered script keeps its own threshold. Hot functions use the
[managed background workers](tier0-background-tierup.md); the existing
`FERROSCRIPT_TIER_ASYNC=0` diagnostic selects synchronous promotion. Pools
start on the first hot request, hold at most the existing bounded queue and
in-flight jobs, and are dropped with the Store. Pending compiles are drained
at the CLI turn boundary. There is no on-stack replacement.

Expected benefit: avoid frontend/native emission, Wasmtime compilation and
native-code retention for eval bodies that never become hot, especially the
unique Closure and jQuery chunks in CodeLoad. Remaining work includes source
conversion/parsing, names, bytecode/data placement, opcode dispatch and native
compilation of unsupported or hot bodies. A surviving eval closure may retain
its source and namespace; the existing dynamic-unit census releases dead units.

The focused eager-script test checks direct eval scope, strictness and mapped
arguments, all constructor kinds, exact source reflection and actual worker
promotion at threshold 2; interpreter-only mode dispatches no native work.
The standalone fixture guards dynamic construction for the whole-module runner.

## Initial release measurements

Three interleaved runs, exact published Zoo QuickJS-NG, CPU 14 under both
host measure locks. Host shared; medians of scores, least whole-process RSS.
Runtime seeded untimed; cold has no script/unit cache, warm has cached units.

| CodeLoad | Eager | Eval tier 0 | QuickJS-NG |
| --- | ---: | ---: | ---: |
| Cold score | 337 | 3412 | 18637 |
| Warm score | 355 | 3757 | 18878 |
| Cold peak MiB | 131.86 | 91.05 | 77.11 |
| Warm peak MiB | 132.76 | 96.16 | 58.28 |
| Cold minor faults | 76089 | 16159 | 21097 |
| Warm minor faults | 83826 | 16668 | 21741 |

Fixed Closure+jQuery pair: three interleaved instruction repetitions on CPU 24,
setup-only subtraction. Eager/eval tier 0/QuickJS steady instructions are
**5.1555/0.3503/0.1072G cold**, **5.1952/0.3886/0.1072G warm**. This establishes
about a **93% instruction reduction**, distinct from Octane's timed score.
Frozen main `8b7618cf` is about 5.1975G cold and 5.2369G warm.

Three interleaved first-call runs on locked CPU 15: constructing an unused
350-operation eval function takes **32 -> 2 ms** cold, its first call **0 -> 0 ms**;
Function construction **27 -> 1 ms**, first call **0 -> 0 ms** (Date.now resolution).
The first Closure/jQuery load takes **33/467 -> 8/38 ms** cold and
**41/430 -> 14/32 ms** warm. All result checks agree.

Raw scripts, receipts and logs live in `target/eval-tier0/`. Full cross-workload
measurements and the default-policy recommendation follow after validation.


## Avoiding repeated translation

The first interpreter-first profile showed jQuery compiled twice per load:
its 345,348-byte data exceeds the native compiler's `16 KiB + 3 * source`
arena estimate. Positive-tier dynamic units now estimate `16 KiB + 4 * source`.
Eager native requests keep their estimate; overflow retains the existing retry.
This is a size estimate, not an accepted-source limit. The arena reuses its tail,
advances by actual data, and grows the terminal region in place. Untouched
reserved pages are not a new payload copy or retained source root.

Three paired CPU-24 repetitions against the frozen first policy binary:
steady instructions fall **0.3500 -> 0.2350G cold** and
**0.3885 -> 0.2733G warm** (about **33% / 30%**). Eager remains
**5.1557 / 5.1950G**; exact Zoo QuickJS is **0.1072G**. Whole fixed-call peak
RSS leasts are **61.04 -> 61.04 MiB cold**, **61.35 -> 56.34 MiB warm**;
this does not establish a resident-memory win. Minor faults are
**7098 -> 6806 cold**, **6281 -> 6048 warm**. Diagnostic logical linear memory
is **1,507,328 bytes before and after**. The jQuery translation count is two
before, one after. No unit-format or cache-identity change is needed.

The first policy instruction sample (419 samples, coarse attribution) put
Cranelift/register allocation at about **8.9%**, frontend/numeric emission at
31.4%, allocator routines 7.2% and memmove 4.5%. Further Cranelift tuning is not
justified by this profile; frontend representations and fallback modules remain.
