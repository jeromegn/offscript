# Compact installed lazy bodies

In the indexed-function configuration, a compiled lazy body now installs its
code-table index and PLAIN flag directly. Previously every installed body
created a full internal Function, set its strictness and length, and retained
it in the lazy-body array. Only its code and PLAIN flag were subsequently
read. The original JavaScript closures remain unchanged, including their
identity, source, name, arity, prototype, realm and captured scope.

Each record is an i64 containing the unsigned code index in its low word and
the PLAIN flag in its high word, biased by one so zero means missing. Code
zero remains a valid installed value. A directory allocates pages of at most
64 records on demand; the last page has only the remaining ids. Thus a sparse
visit retains four bytes per 64 program ids, directory/header alignment and
at most 512 bytes of record capacity per touched page. Dense record payload
is eight bytes per id. Completed entries retain no host buffers, Function
objects or temporary installer scopes. All state belongs to the store.

The compiler preserves ordinary Function creation sequences through table
lowering, scalar adapters and call-protocol marking. It then replaces only
the known installer sequences and checks that every expected installer was
replaced. The code index still names the final JSArgs adapter; the PLAIN mark
still reflects receiver conversion and call-budget accounting. The original
three-argument runtime helper remains as a compatibility adapter so earlier
typed compiler passes see a valid call shape. The non-indexed configuration
keeps its existing Function representation.

First use looks through the directory and page, loads the packed record, and
heals the original closure exactly as before. Its body still receives the
original scope, receiver, arguments and metadata. Already healed calls do not
execute this lookup. The extra page indirection trades a bounded amount of
first-use work for avoiding whole-program record allocation on sparse visits.

The focused runtime regression measures retained GC bytes after collection,
including array headers and alignment: for 1,003 ids, installing only the last
id retains **464 bytes**; installing every id retains **8,624 bytes**. It also
checks a final 43-entry page, reverse page order, replacement, code zero,
the largest nonnegative i32 code, flag masking and the missing-body path.
These are live GC measurements, not process RSS or allocation-traffic claims.
The former representation additionally retained one Function per installed
body; native module maps, original closures and unused per-function stubs
remain costs outside this change.

The 16-test lazy library selection passes, including real stub semantics,
native cache reuse, closures, constructor/reflection protocol, property
invalidation, multiple batch sizes and the non-indexed fallback. The 12 lazy
JavaScript regressions in both compiler configurations and all
160 optimized Function.prototype.toString Test262 variants pass as well.
Logs and
subsequent immutable-release performance evidence are under
`/data/ferro-agents/lazy-advantage-20261031/runtime/`.
