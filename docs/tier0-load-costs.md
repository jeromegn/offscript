# Tier-0 cold-load costs

This lane starts from integration `ed5b51ca`. It leaves bytecode coverage, Scope
storage and fallback granularity to the other lanes. Tiering remains opt-in.
Measurements and the checkpoint receipt are appended to `tiered-execution.md`.

The original accounting put 40.612 G instructions in Full Wasmtime compilation,
17.291 G in the Rust frontend beyond parsing/bytecode, 3.559 G in Boa, 0.950 G
in Oxc/bytecode, and 4.068 G in an unexplained residual. The interpreter's entire
load execution was 0.241 G instructions. The expected benefit of this work is
less compilation and metadata for thousands of small native helpers; dispatch
optimization cannot close the cold-load gap.

## Measurement boundaries

`bench/tier0/load-cost.py` now seeds only the shared runtime and copies that seed
into a new cache for every sample. Previously its seed executed the whole input,
which warmed the independently cached RegExp and Intl engines. Subtracting those
warm execution windows from a CLI cold load incorrectly left their compilation
in the residual. The probe has independent engine-compile windows, a total
window, and an optional CLI host mode to include ordinary cache publication.
Nested instruction windows must be subtracted, not added to their parent.

`--config bowser` selects the quick compiler explicitly: opt-level none,
backtracking register allocation, no inlining, epochs and no fuel. It follows
`examples/native_probe.rs`, including its stack and initial heap settings.
It changes the initial unit's compilation, while tier-0 promotions retain the
existing Full policy. This measures that host configuration without modifying
Bowser or changing the CLI's default bootstrap policy.

## Sharing native creation sequences

Native helper code has no JavaScript identity. Each call still allocates its
own Function, borrows the same Scope and receives the original `this` and
arguments. After binding and source-descriptor resolution, identical straight
line helpers can share code, with differing i32 immediates stored in immutable
site records. Instructions, types, locals and all other operands must match.
Helpers reading constructor metadata, declaration islands, control flow and
unmatched code retain their general implementation.

A record contains the code-table index and varying words. Bit 31 of a closure
opcode's operand identifies a record; ordinary operands retain their code-index
meaning. The otherwise unused fourth helper argument carries its record address
as an i31. Names, descriptor addresses, private binding keys and flags are loaded
from the record rather than conflated across sites. The existing helper ABI and
closure factory preserve closure/prototype identity, source text, mutable
captures, arity and inferred names.

After table lowering assigns initial-unit code indices, patch cells can be
serialized into the bytecode and records. The unit linker already checks its
fixed table base. The optimized ABI therefore needs no large native function
containing thousands of initialization stores. The unoptimized funcref ABI
retains its runtime holder initialization.

All shape keys, grouping maps and patch vectors are compilation-local. Records
have exactly one script-unit lifetime and add no GC roots or per-call objects.
Sharing occurs after native lowering and body passes: those passes still visit
the temporary helpers. This is a remaining frontend cost, not a claimed saving.

## Boa boundary

Deferring Boa is not a switch in the current structure. Its complete AST still
drives lazy selection, early errors, static-name ordering, native island lowering,
function-source descriptors and closure creation metadata. Scope analysis feeds
native lowering and binding resolution. Removing it for interpreted functions
requires producing that metadata directly from Oxc and parsing only native
ranges with equivalent early-error and lexical-context checks. Replacing a Boa
body with empty text would lose both checks and captured-name information.
This lane does not make that incompatible substitution.
