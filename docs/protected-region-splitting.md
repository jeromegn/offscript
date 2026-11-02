# Bounded native compilation of protected regions

The Bowser integration found two outlined functions of 3,239,084 and 1,874,455
bytes in a 54 MB YouTube Wasm unit. The existing splitter treated each whole
`try` statement as one indivisible statement. Replacing only these two bodies
with traps, for diagnosis only, let native compilation finish in 32.1 seconds
at 1,475,144 KiB peak RSS; the original unit exhausted its allocation limit.
This identifies oversized protected regions as a native compiler memory target.

Ordinary large blocks without lexical environments now retain their statement
boundaries, as large function bodies already did. Suspending functions,
derived constructors and blocks with resource disposal keep the old path.
The splitter visits nested structured lists before outlining the outer body.
Each helper receives locals shared with the enclosing function and returns
updates on normal completion. Existing restrictions on external branches,
returns, non-defaultable locals and shared-local counts remain in force.

A helper that throws cannot return updated locals. Within a protected region,
a chunk therefore stays inline if it writes a local read outside its containing
list. The read analysis includes handlers, finalizers and other enclosing code;
it deliberately rejects some safe chunks. Captured bindings continue to use
shared Scope cells, whose mutations remain visible when a helper throws.
Locals used elsewhere are never moved exclusively into a nested helper.

The traversal clones one instruction at a time and shares nested lists, avoiding
an extra full instruction/string representation for every nesting level.
Small blocks have unchanged lowering. Unit tests assert both nested outlining
and conservative rejection of exception-visible local writes. The JavaScript
regression checks large nested try/catch/finally, throws partway through a region,
captured state and early returns in optimized and unoptimized configurations.
