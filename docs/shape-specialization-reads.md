# Guarded reads from a compact object

Whole-program compilation can see clusters of named property reads such
as `var a = record.first, b = record.second`. The usual read helper already
knows the layout of an ordinary compact object after a successful own
data lookup. Calling it twice repeats the receiver cast, internal-value
check and shape lookup, particularly in large functions where the native
compiler has little room to inline.

## Lowering

The late pass in `src/object_cse.rs` recognizes adjacent reads from the
same local, separated only by a write to a different local. A single
receiver decode supplies the shape word. Before writing any destination,
the generated code checks **every** site's primary word against that
shape. On success each value comes from the current backing array at
the recorded slot. The original code runs in full on any miss, including
a miss at the last site. It can therefore invoke a getter, handle a proxy,
read inherited properties, or throw in the original order.

Shape IDs are immutable and never recycled. The positive own data layout
uses a different encoding from the accessor and prototype plans. A layout
change or dictionary promotion forces a fresh lookup. The pass introduces
no new cache, retained receiver, or per-read allocation.

Separate reads from a local used for three or more named reads at function
or loop level get independent guards. Every guard rechecks both the receiver
and its current layout. A callback, alias write, reassignment, or branch
between such reads cannot leave a stale slot in use. Nested arms still
qualify for the adjacent-read optimization.

The whole-program budget is eight sites per function and 192 per module.
Three scratch locals are shared by all groups within a function. Limiting
expansion in large initializers leaves room for application code compiled
later. Separately linked units retain their existing receiver-sharing pass.
When live Tier 2 is enabled, whole-program code keeps the original sites
so the profiler can count repeated hits and learn when to hoist a load.
Otherwise a successful early guard would hide the hits needed to trigger
recompilation. The live Tier 2 test checks specialization and deoptimization
across a deletion, a getter and a prototype change.

## Verification

The `shape-specialization-reads` regression exercises an adjacent group,
separate reads around a callback, reassignment of the receiver, reordered
fields, changes from data to accessors, inherited getters, exceptions,
dictionary promotion, a null receiver and a proxy. The optimized triplet
uses one receiver guard for three reads. Inspection of the 12-card
catalog's HTTP and script bundles with live Tier 2 off confirmed that both contain one
guard shared by the two VNode field reads, independent guards for three
renderer hooks and seven guarded field reads in the product component.
