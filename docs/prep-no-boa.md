# Direct tier-0 creation and evaluation

Base: `5ecb6039`, branch `agent/prep-no-boa`. No Boa parsing or native
lowering during direct script preparation. Cache identity: v58.

## Class evaluation

Oxc emits class declarations/expressions, inferred names, heritage, constructor
creation, methods/accessors, computed keys, fields, private environments and
static blocks directly. A fixed typed intrinsic dispatch reads the existing
bounded register window; it allocates no JS argument array and crosses no host
boundary. Helpers are the same runtime operations used by native lowering.
Class source descriptors retain whole-class text and the constructor's lazy ID.

Constructors and methods use existing super/new.target/private bytecode.
Contextual arrows capture the shared receiver cell and home object. Private
slots follow native declaration order, including complementary accessor pairs.

Field/static-block callbacks are internal interpreted bodies with promotion
explicitly disabled. Initializer expressions are emitted before their class;
an unsupported initializer preserves the complete native class fallback.
Static blocks borrow their statement slice without copying the oxc AST.
Static initialization follows all computed keys and method installation.
Instance brands precede instance fields. Instance initializer state is rooted
through its constructor's otherwise unused receiver slot, and dies with it.
Classes involving direct eval preserve the existing native context fallback.

Costs: fields retain one internal Function per initializer, a linked field entry
(four reference fields and one i32), and one two-reference head/tail container
per constructor with instance fields/brands. This avoids a process/store-global
root and quadratic appends, but costs more guest objects than a compact field
record would. Static callbacks are released after evaluation. Ordinary classes
without fields allocate no field container. Preparation-only field/name maps are
included in catalog memory accounting and die after emission. Callback bodies
are eagerly emitted; lazy body emission remains a separate optimization.

The direct island planner now visits other declarators in a declaration that
contains a class, and visits heritage/computed-key expressions. Missing those
sites silently forced the enclosing 2.66 MB base function native in the first
measurement; the corrected result below is the useful class checkpoint.

## Object methods and accessors

Literal methods/accessors use the same fixed intrinsic dispatch and existing
literal-property helpers. Computed keys precede function creation; source order,
enumerability, method names and home objects are preserved. Computed property
names reach anonymous class constructors before their static initialization.
Suspending object methods retain their creation fallback until the suspension
creator step. No argument vector, native helper Function, cache or global root
is added for these definitions. Focused object checks pass at inf and 2.
The page first-use batch falls to 401 functions / 53,102 source bytes.

## Tagged templates

Template data contains normalized raw UTF-16, optional cooked UTF-16, and the
script/namespace/source position used by native promotion. The existing frozen
template helpers create arrays only when a site executes. Its constant-table
cache and existing template registry preserve identity after promotion; neither
is scanned on a repeated interpreted call. Retention follows the existing Store
lifetime of template sites. A new site adds a 20-byte header plus 16 bytes per
quasi, in addition to deduplicated string bytes and the arrays when evaluated.
No native template helper or argument wrapper is created. Tag receivers and
substitution evaluation retain the existing bytecode path.

Focused template corpus at 2: 6 variants, 86 entries, 50 promotions, no failures.
Independent templates at inf: 6 variants, zero heat promotions, zero first-use
native compiles. Includes identity across promotion, frozen/raw/cooked arrays,
invalid escapes, empty quasis and tag receivers. Object Test262: 573/573 pass.

## Compiler telemetry

`LazyTotals` preserves `compilations` and adds `heat_promotions` and
`first_use_compilations`, including native-cache installations. The interpreter
directory classifies the requested function, including independent namespaces.
Independent tests assert zero heat promotions below the threshold and report
first-use native compiles. Stats print batch membership by construct. Counts
include speculative siblings selected by the existing source-size batching.

## Measurements

Single-CPU `e2e.py`, shared engines, one repetition; page output matches.
Historical baseline supplied by integrator: 84.2G instructions, 23 batches,
1,551 functions / 1.37 MB of source.

| Step | Page instructions | Native batches | First-use membership |
| --- | ---: | ---: | --- |
| Classes, corrected | 22,354,468,036 | 2 | 0 classes; 16 objects; 3 templates; 149 suspension creators; 249 regexps |
| Object methods/accessors | 22,097,410,942 | 2 | 0 classes/objects; 3 templates; 149 suspension creators; 249 regexps |
| Tagged templates | 22,079,579,904 | 2 | 0 classes/objects/templates; 149 suspension creators; 249 regexps |

The first-use batch contains 417 functions / 55,884 source bytes; the other batch
is one heat promotion (46 bytes). Page time 3.04 s, peak RSS 242,952 KiB.
The discarded planner-blocked run was 292.14G, compiling the entire base owner.

Base-only `tier0_prepare base.js total`, acknowledged perf FIFO, `instructions:u`:
3,450,399,670 instructions, 0.464 s, shared entry, 3,598,851 unit Wasm bytes.
Preparation emits 15,155 reachable interpreted bodies instead of retaining their
native class owners. This is above the supplied 1.63G preparation result; eager
bytecode/body metadata is now the cost to address, not restored Boa preparation.
No RSS saving is inferred from native batch reduction.

## Focused validation and integration

- Infinity corpus: 8 optimizer variants, 634 interpreter entries, 4 native
  compilations, zero failures (includes regexp/object contexts not yet ported).
- Threshold-2 class constructor selection: 4 optimizer variants, 84 entries,
  42 native compilations, zero failures.
- Test262 class definition/name-binding: 142/142 pass.
- Class elements: 3009/3049 initially pass; after context/home-object fixes,
  14/40 failed variants recover. The remaining 26 also fail with tiering off
  (24 private-eval dynamic-compiler failures, 2 unsupported private patterns).
- Agent workflow check passes. The pre-existing Cargo.lock change is excluded.

Gate directories: `language/statements/class`, `language/expressions/class`.
Next steps: direct object methods/accessors, templates, suspension creators;
then rerun the focused selection with optimization enabled and independent units.
