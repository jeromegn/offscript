# Lexical context in arrows inside derived constructors

Arrows in derived constructors now retain their lexical `this`, `super`
property receiver, and `new.target` across nested arrows and asynchronous
suspension. A shared context cell distinguishes an initialized `undefined`
receiver from the uninitialized derived `this` state. Context is allocated
only when an arrow captures it; non-capturing arrows keep the ordinary path.
Reads before `super()` retain their reference error, and super-property
assignment uses the resolved receiver with the correct evaluation order.

Calling `super()` from inside an arrow remains explicitly unsupported. Deleting
a super property inside a derived-constructor arrow is also rejected rather
than compiled with an incorrect receiver.

The combined candidate passed the serial derived constructor (18), super
delete (4), tail-call (7), resource-management (17), and shared-builtin (7)
tests. In a matched seven-file pinned Test262 cohort it improved from 4/14 to
10/14 variants passing: four previously unsupported and two runtime-failure
variants now pass. Four variants remain unsupported. The fixed core and Annex B
sample remained 462/559 passes with zero individual status changes. This sample
is a stratified regression check, not an overall conformance estimate.

A Offscript-only execution probe used separately compiled Wasm, two warmups and
three alternating measured pairs. One million ordinary constructions measured
median 627 ms before and 624 ms after; 500,000 non-capturing derived
constructions measured 470 ms before and 462 ms after. Checksums matched.
These small differences are not a general performance claim. The ordinary and
derived Wasm programs grew by 692 and 774 bytes respectively. The baseline
rejects captured derived arrows, so their candidate-only median of 290 ms for
250,000 constructions is not a before/after comparison. Capturing arrows
allocate one shared context cell per relevant constructor invocation.
