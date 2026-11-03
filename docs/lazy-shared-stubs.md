# One shared entry for unhealed lazy closures

The indexed runtime now creates lazy closures through one factory and one
shared JSFunc trampoline. A closure remains an ordinary, distinct Function
with its original captured scope, strictness, source descriptor and observable
properties. Its source descriptor keeps the existing 16-byte reflection
prefix and appends a four-byte lazy id. The trampoline reads that id from the
current Function and enters the existing body lookup/healing protocol.

Previously each deferred function emitted a separate Wasm stub whose body
only supplied its id and code index to that protocol. These stubs also needed
native compilation, code-table entries, scalar-table adapters and Wasmtime
module metadata in every initial program. Distinct temporary stubs still
exist during binding/capture analysis. After source descriptors and captures
are resolved, the compiler rewrites their creation sequences in place and
removes their definitions before table/scalar lowering. The new factory both
creates the actual closures and anchors the trampoline in the runtime code
table; no unused anchor is added.

The trampoline explicitly reads `current_function`, so it stays a protocol
observer and its unhealed closures never acquire PLAIN incorrectly. Its first
call forwards the same scope, receiver, arguments and metadata as before.
Healing replaces only the original Function's code and adds the body's PLAIN
bit. Later calls execute the body directly. Bound/proxy calls, constructors
and reflective changes continue to use the original Function. The fallback
without indexed function tables retains separate stubs.

Source-site deduplication includes the lazy id: the same script text loaded
twice can create two functions with the same reflection identity and range
but different captures and lazy ids. Optional ids use the NonZeroU32 niche,
preserving the existing Site/key layout size on the 64-bit compiler host.
The persisted id is the unbiased u32. Ordinary source descriptors do not
gain bytes. The shared path adds four bytes per lazy descriptor. If those
extra words would exceed the existing 23-bit descriptor address range, source
resolution restores the original 16-byte records and their original
deduplication identity, and the compiler keeps separate stubs. The check uses
the actual data placement, including reuse of an earlier equal blob. The
non-indexed configuration also retains the original descriptor format.

Both instruction rewriting and definition removal are linear. Removing unit
functions preserves the frozen RuntimeView and the keys/order of surviving
definitions; it does not clone the runtime's shared bodies or rebuild the
whole module once per stub. Temporary name sets borrow the existing stub
names and die with compilation. Program descriptors and source remain under
their existing bounded ownership rules.

For the existing base workload, the expected structural difference is 11,468
fewer initial stub bodies/table entries for 45,872 additional source-metadata
bytes, plus the two fixed runtime helpers. The deferred batches still contain
their compiled bodies, and the original JavaScript closures still allocate.
Native code/module sizes, first compilation, learned loading and process RSS
must be measured separately; this source census is not a runtime-speed claim.

The 18-test lazy library selection passes. The added regression loads the
same source twice, reflects and changes name/length/prototype before first
use, calls the closures in reverse order, checks distinct captures after
healing, and constructs through a healed closure. It runs with default,
indexed non-scalar and unoptimized options at one-byte and 64 KiB batching.
An address-boundary regression checks fallback and legacy deduplication near
the 2 GiB limit of an `i32` address (32 MiB while descriptors were word
addresses in 23 bits) without allocating that much data, and verifies reuse
of an earlier extended blob. Export/global/table/raw-reference guards reject unexpected
remaining references before deleting a stub definition.
The 14 JavaScript regression cases in both compiler configurations and all
160 optimized Function.prototype.toString Test262 variants pass as well.
Logs and immutable release evidence belong to
`/data/ferro-agents/lazy-advantage-20261031/runtime/`.
