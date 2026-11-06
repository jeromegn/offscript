# Tier 0 first-use native exceptions

The requested duplicate-parameter, eval, initializer, async-resource and BigInt
paths now interpret below the tier threshold. The pinned class-context script
also needed object environments and Annex B block functions; these now interpret
instead of compiling the whole script as a first-use preparation recipe.
Catalog/preparser code and the Test262 infrastructure are unchanged.

## Representation and cost

- Duplicate parameters share one binding per name. Scope initialization stores
  the last parameter index in flag bits 9 and above. Mapped arguments visit only
  final positions, including when the final actual argument is missing.
  Scope-free duplicates initialize registers directly without allocating a
  Scope. Unique register parameters keep their existing bulk copy path.
  Duplicate detection uses no set for up to 32 parameters; larger signatures use
  a temporary set. The binding-table size is unchanged.
- BigInt literal bytecode reads normalized decimal digits from immutable UTF-16
  data into one I32Array and calls native lowering's `bigint_from_digits` helper.
  No guest String or host crossing is added. Data uses two bytes per digit;
  existing BigInt conversion/arithmetic allocations remain.
- Direct eval carries 16-bit caller flags and a private-name list shared within
  each body and interned in unit data. Parameters, spread calls, arrows, methods,
  constructors and field initializers call the existing eval helper. Lexical
  arrows reuse the this/new.target cell. Parameter eval has a separate body-var
  environment. Eval metadata adds nine bytes per site; ordinary calls do no eval
  work. Sloppy bindings named eval/arguments no longer force native execution.
- Async disposal uses native helpers and suspends the caller's existing frame.
  Nullish resources, plain synchronous resources, sync fallback, thrown calls,
  rejected results and SuppressedError follow native ordering. Resource for-of
  heads get fresh bindings and dispose before iterator closing. Synchronous
  scopes retain compact opcodes. Async cleanup adds bounded frame registers and
  inline bytecode per exit, without an extra disposal Promise/final await.
- Object environments use dedicated lookup opcodes only in affected functions.
  Var/destructuring references resolve before initializer/property side effects.
  Scope exit drops the frame's reference; captured object environments stay live
  through closures. Block functions initialize at block entry, with conditional
  Annex B copies, duplicate handling, lexical/parameter exclusions and implicit
  blocks for if-clause declarations. Explicit arguments bindings keep correct
  slot ownership and release behavior.

Fixed runtime dispatch/helper code and retained unit bytecode/eval metadata
increase. Live async frames keep bounded register buffers until completion;
BigInt digit arrays and existing helper argument arrays remain temporary costs.
Total resident memory and generated runtime size were not benchmarked.

No new global cache or unbounded queue was introduced. Completed interpreter
frames release roots and async resource links are detached as consumed. The
cache identity is `tier0-object-environments-v80` for the unit metadata/opcodes.

## Validation

- `tier_boundaries_execute_and_tier_up` requires zero first-use work and zero
  native preparation contexts for the class fixture, while still checking heat
  promotion at threshold 2. The final repeat passed after the register
  optimization; it completed before the queued-run cancellation attempt.
- The independent corpus now rejects any native translation attempt, compilation
  or first-use work below its threshold. The filtered `tier0-*` selection covered
  182 cases in both optimization modes with zero native work at infinity.
- Focused setup/Annex B/with/parameter/arguments cases passed at infinity. Setup
  cases at 2 retained heat promotions and zero first-use work.
- A focused Rust test extracts the eval/initializer fixtures' source, exercising
  direct data entries at infinity and 2 in both modes. The JS wrappers guard
  direct-eval source for ordinary whole-module hosts; field-arrow early errors
  are checked by the extracted direct-entry run.
- All five added whole-module JS regressions pass. They cover duplicate mapping
  and missing arguments, async cleanup/iteration/errors, eval environments,
  initializers, block functions and reflection.

Test262 selections (passing variants / total):

| Selection | Threshold 2 | Tiering off |
| --- | --- | --- |
| statements/function + expressions/function | 1267/1267 | 1267/1267 |
| eval-code + expressions/async-function | 613/615 | 611/615 |
| statements/await-using + statements/using | 336/342 | 332/342 |
| built-ins/BigInt | 154/154 | 154/154 |

Function, eval and resource counts above use optimized runs, except the
threshold-2 BigInt selection (also covered by optimized interpreter regressions).
The two threshold-2 eval failures also fail with tiering off. Resource failures
are six module cases; tiering off additionally rejects four async-generator
variants. Optimized with + Annex B function-code passes all 341 variants.

No checkpoint gates, Zoo, preparation benchmarks or RSS measurements were run.
The measured effects here are compilation counters and correctness results;
lower first-use latency/native memory is expected, not benchmarked.

## Remaining limits and next step

Closures captured inside with, and eval arrows created in field initializers,
stay interpreted after heating: detached native bodies lack their enclosing
object-environment/field early-error witnesses. Other contextual functions still
promote. Extending native promotion's context descriptor would remove this
restriction. Existing bytecode size/register/unsupported-syntax compatibility
fallbacks remain; the strengthened corpus assertion exposes any exercised one.

The integrator should run lane-check and the full independent corpus at infinity,
then the requested Test262 directories and perf gates. Keep the seven Test262
paths above, plus language/statements/with and annexB/language/function-code.
