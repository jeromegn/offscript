# Class private elements

Private names now have identities created for each class evaluation and are
resolved through nested class environments. Private elements use hidden own
brands and slots instead of public property names, with separate instance and
static storage. Fields, methods and paired accessors validate the receiver;
`#name in value` checks the same private brand. Duplicate initialization is
rejected, including when a derived class stamps an object returned by its base
constructor. Class constructors also reject ordinary calls before parameter
initialization. Explicit `super()` lowering remains unsupported.

On nine matched pinned Test262 files, the result improved from 6/18 to 18/18
passing variants, including repeated class evaluation, accessors, shadowing,
private `in`, and duplicate initialization. Seven parse-negative files (14
variants) reported parse-phase SyntaxError on both baseline and candidate.
Reports: `/data/private-fields-baseline-matched.json`,
`/data/private-fields-duplicate-stamp-matched`,
`/data/private-fields-parse-negative-baseline`,
`/data/private-fields-parse-negative-matched` and
`/data/private-fields-unresolved-private-parse`. Existing computed-class,
receiver and logical-assignment tests passed; the explicit-super test remains
ignored.
The combined fixed 559-variant stratified sample improved from 439 to 443
passes, with four expected readonly-accessor and duplicate-initialization
variants changing status and no other changes. This sample is not an overall
conformance rate; report: `/data/offscript-private-every-integrated-sample-559`.

No field was added to the common Scope, Object or PropertyMap representations.
One private-brand reference was added to the cold Interner: under Wasmtime 50's
current 4-byte reference/i32 fields and 8-byte aligned GC header, it occupies
existing padding and the Interner remains 32 bytes. That is a layout calculation,
not an RSS measurement. A private-bearing receiver lazily creates brand storage
and per-slot value and state arrays; their payload totals 8 bytes per slot, plus
array/record headers and allocator rounding. Private-class evaluation also
allocates an environment and descriptors. Ordinary instances allocate no
private storage. Every class constructor now checks its construction metadata;
that adds work even for classes without private elements. In five alternating
guest-timed samples of 300,000 ordinary class constructions and reads, the
baseline median was 208 ms (206–208) and the candidate median was 252 ms
(250–252), about 21% slower in this small probe. Checksums matched; this is not
a general application benchmark. The equivalent ordinary probe Wasm grew from
1,092,656 to 1,097,941 bytes (+5,285). A direct inline form of the guard did
not improve the result, so the simpler correct guard was retained. Application
RSS and the net allocation or retention change were not measured.
