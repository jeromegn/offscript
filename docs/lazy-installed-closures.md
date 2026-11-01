# Creating closures from installed lazy bodies

The indexed lazy factory now checks its existing body directory when it creates
an ordinary source closure. If that id already has a compact installed record,
the new Function starts with the compiled code and the record's PLAIN flag.
Otherwise it keeps the shared trampoline. Creating a closure never compiles a
body or installs a page.

The recurring cost was one first-call protocol/trampoline/body lookup/healing
sequence for every fresh closure, even after its body was installed. The new
path adds a bounded directory/page lookup at creation and avoids that sequence
for already installed bodies. Early creation with no directory adds only the
null-directory branch. A closure created and never called still pays the lookup,
so the balance depends on how often such closures are created and invoked.

This is specifically the shared indexed factory. The selector stops traversing
when it defers a parent; nested functions translated inside that deferred body
are already eager compiled functions. Their repeated creation does not gain
from this change. In particular, no claim is made that the observed Acorn guest
instruction gap consists of repeated lazy closure healing. The legacy source
address-limit path and unindexed configuration keep their previous behavior.

Every creation still allocates a distinct Function (48 bytes with the current
GC layout). Its scope, home-object setup, prototype, source descriptor, name,
arity and identity follow the original construction path. Only the installed
code and masked PLAIN bit are taken from the record. `fs_function_with_site`
still supplies source metadata and the current realm/strictness flags. Observer
bodies retain the call protocol; PLAIN bodies count their own calls from their
first invocation. There is no first-stub budget compensation on a direct call,
no extra host crossing, no new retained cache or metadata, and no change to an
ordinary eager factory. The runtime helper's code grows modestly; release size
and performance remain measurement questions.

The new Function and page references are Wasm locals during construction.
The directory remains rooted by the existing runtime global. The lookup checks
null directory, directory bounds, null page, partial-page bounds and the zero
missing sentinel. Code zero is valid after subtracting the record's bias. It
reads the lazy id at source-descriptor +16 only on the shared-layout factory
path. It does not call `fs_lazy_body`, whose missing path would compile.

Focused regressions cover the emitted runtime's code/flags before a closure's
first call, sparse/partial/missing records, code zero, post-GC operation and the
single 48-byte allocation. A JavaScript fixture creates new closures after the
first batch installation and compares eager/lazy behavior with one-body and
64KiB batches, default and non-scalar calls, and the unindexed fallback. It
covers captures, fresh identity/prototypes, reflection mutation, strict/sloppy
receivers, mapped arguments, bound/proxy calls, `new.target`, current function,
throw restoration and equal cold/installed PLAIN recursion limits. Existing
native-cache replay tests also remain part of the selected lazy suite.

Measurement and validation evidence is kept under
`/data/ferro-agents/lazy-warm-fix-20261101/closures/`. Correctness evidence does
not establish a speedup; the integrator controls immutable release comparisons
and quiet measurement windows.
