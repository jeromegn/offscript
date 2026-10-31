# Encoded data literals: recovery validation

Recovered `eb6783012fae2e07e462d66de77c2d1c8be5e5c5` onto trunk
`c12150767caa1a3bbc87fe15a638b4e2b646c2d2` as `e3acad7b`.
The separate parser/interner optimization and later source-buffer/code-layout
experiments are excluded from this candidate. The encoding and original
measurements are described in [large-scripts.md](large-scripts.md#data-literals).

## Correctness follow-ups

Raw segments retain their classification across REPL cells. Cells carry their
raw offsets alongside their retained data, and reconstruction excludes those
offsets from string deduplication. Final name tables and runtime manifests also
exclude raw segments. The compiler-only REPL regression checks the emitted
name-table offsets over three cells; the runtime regression checks retained
strings, computed property keys, mutation and fresh nested identities.

The dynamic-unit regression compares the encoded literal with ordinary
lowering, including its nested array, then checks nested freshness and reads
the retained values from another dynamically linked unit. It runs both compiler
configurations.

## Allocation and memory model

Encoding runs once per compilation. Evaluation reads the encoding in one pass,
allocates the objects and arrays required by the literal, and leaves strings as
views into immutable linear-memory data. The cursor is one integer global; it
does not retain GC values. Raw-data classification is bounded by the number of
encoded segments in the compiling module or retained REPL cells.

Name-table builders now accept borrowed iterators. Filtering raw segments no
longer copies every remaining name's UTF-16 payload into a temporary vector.
The unoptimized name table reserves its final buffer and writes fixed byte
arrays directly, removing per-entry temporary vectors. Sorting still allocates
a vector of borrowed name references; the hash index and serialized tables
remain necessary outputs. Filtered iterators require an extra counting pass
for exact allocation. Owned runtime name snapshots, REPL data snapshots and
unit-data emission still copy data where their independent lifetimes require
it. No new resident-memory or instruction-count benchmark was run for these
follow-ups; the historical measurements are not measurements of this recovery.

## Focused checks on 2026-10-31

All commands ran in the fresh `recovery-data-literals` worktree with:

```sh
export FERROSCRIPT_AGENT_BUILD_SLOTS=1 CARGO_BUILD_JOBS=2
export FERROSCRIPT_AGENT_UNIT_SLOTS=1 RUST_TEST_THREADS=2
export FERROSCRIPT_AGENT_TEST_SLOTS=1 FERROSCRIPT_AGENT_TEST_JOBS=2
export FERROSCRIPT_AGENT_TEST_MEMORY_MAX=4G
```

```sh
scripts/agent-cargo.sh test --lib -- literals
FERROSCRIPT_JS_VARIANTS=default,unoptimized FERROSCRIPT_JS_THREADS=2 \
  scripts/agent-cargo.sh test --test js_regressions -- data-literals json
scripts/agent-cargo.sh test --test repl -- encoded_data_literals_keep_values_and_names_across_cells
scripts/agents.py check --path . --base test262/trunk
git diff --check
```

Results: two library tests passed (including both configurations in the
dynamic test), twelve JavaScript cases passed (six scripts in both
configurations), and the REPL runtime regression passed. Local logs are
`/tmp/recovery-data-literals-unit-final.log`,
`/tmp/recovery-data-literals-js-final.log` and
`/tmp/recovery-data-literals-repl.log`. The branch/path and whitespace checks
passed. Broad Test262 and the normal merge/performance gates remain required
before integration.

Validation is still in progress: review identified that the dynamic linker's
value-only name classifier sees references in Wasm instructions but not object
member keys embedded in raw encodings. A map-local name (for example, longer
than the runtime-name budget allows) that is also constructed as a string value
could therefore be misclassified. This checkpoint must not be merged until
that case is reproduced and resolved without changing observable behavior.
