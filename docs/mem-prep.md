# Preparation memory: class-name scope repair

Branch `agent/mem-prep`; session starts at `7f55fc52` and merges
`land/mem-prep-558bcebc` as `f42570b6` (includes eager oxc and the two
`capacity_stats` call-site fixes).

## Interrupted work

The four uncommitted session-14 edits were saved to
`target/s14-wip.patch` and removed before merging. They are not part of this
repair. Earlier compact-capture and unsupported-body fallback commits remain.

## Cause and repair

The rebuilt merged CLI reproduces exactly ten formerly passing variants in
`language/statements/class`: both modes of the three `scope-name-lex-*`
cases, `static-init-scope-lex-derived`, and `static-init-scope-private`.
The Boa switch passes the six focused name-scope variants.

Oxc represents a class declaration with its outer lexical symbol. The catalog
already records the distinct immutable class-side binding in `class_symbols`
and uses it for capture ownership. Eager lowering's global-name proof used
only bindings whose semantic scope was non-root. It therefore classified a
root class name as global even inside methods, heritage-created closures and
static initializers. Reads/writes bypassed the inner binding; static reads
could reach the still-uninitialized outer binding.

`FunctionCatalog::non_global_names` now also yields root declaration names
from that existing class-symbol table. Eager scripts and promoted native bodies
use the same proof. Non-root class declarations are already covered by the
ordinary binding walk and are not added twice. The correct general scope
lookup handles both reads and writes. No semantic-reference release or parser
capacity changes are needed for this repair.

The JS regression covers independent mutable outer and immutable inner names,
heritage closures, block declarations, named expressions, static blocks and
private static access. No new Rust integration target is added.

## Cost and lifetime

Existing work is one binding traversal plus interning into a compile-local
name set. The added work is one traversal of the existing class-symbol table,
with borrowed string views and entries only for root class declarations.
The iterator allocates nothing and retains no AST/source roots. The existing
name set can grow by the number of distinct root class names; its lifetime
and invalidation remain the current compile boundary. Other global names keep
their shortcut. References sharing these class names now take ordinary scope
lookup, which is required to preserve semantics.

No runtime/unit format, cache identity, pool policy or vendored parser changes.
No checkpoint or performance measurements were run in this session. Expected
preparation overhead is O(class declarations), rather than O(references);
performance, RSS, page faults and generated-size effects remain for the
integrator's lane check.

## Validation

Before repair: the rebuilt default statements/class run has 8,599/8,635 pass,
with exactly ten regressions against `/data/ferro-agents/trunk-status.json`.
The new whole-module regression fails in both configurations before the fix
and passes in both after it. Initial Test262 runs before rebuilding used a
stale CLI and are excluded from these conclusions.

Stable-executable validation:
- All four requested Test262 directories: 17,799/17,827 pass in both default
  and optimized settings; zero regressions against trunk (24 existing runtime
  failures and four unsupported variants).
- Independent corpus, threshold `inf`: 962 cases, zero regressions.
- Whole-module JS regression: both default and unoptimized pass.
- Encode-checked linked corpus at threshold 2: 962 cases, 13,115 interpreter
  entries, 4,471 compilations, zero failures.
- `--lib`: 397 passed, zero failures, 20 ignored.
- Agent path check and whitespace check pass.

Scratch logs are `target/mem-prep-{default,optimized,independent,linked,lib}-final.log`.
Earlier validation attempts replaced running executables and are excluded;
final runs use stable binaries.
Integrator Test262 directories:
- `language/statements/class`
- `language/expressions/class`
- `annexB/language`
- `language/statements/let`

## Next step

Run lane-check and merge-queue gates on this repair. Resume the saved
session-14 preparation work separately after correctness is restored. Larger
preparation-memory claims still need matched integrator measurements; this
repair makes no speedup or memory-reduction claim.
