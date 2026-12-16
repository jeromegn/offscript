# Wide literal shapes, proven string bindings and flat character literals

Three changes for server-side rendering, measured on unbundled Hono 4.13,
Zod 3.25 and Preact 10 `renderToString`:

1. a wide object literal caches its shape per site;
2. `+` treats a binding that always holds a string as a string;
3. empty and ASCII character literals are flat string primitives.

A fourth idea, pooling more literals and making them flat views of shared
byte arrays, was measured and rejected (see
[Rejected: a larger and flat pool](#rejected-a-larger-and-flat-pool)).

## Wide object literals (`oxc_wide_literal`, `crates/wasm-runtime/src/oxc.rs`)

`fs_new_literal` handles literals of up to six keys. A wider literal
used to check the runtime's literal shape table at its own site:

- it read the table slot for its key hash;
- it compared every key of the cached shape with its own (XOR, then OR);
- on a miss, it defined each property inline.

Preact's VNode constructor builds a 13-key literal on every element. That
check cost 13 array reads per VNode. The inline miss path made the
two-line function 6.9 KB of machine code.

Now each wide literal site owns one mutable global,
`$fs_new_site_{namespace}_{n}`, of type `(ref null $PropertyShape)`.

**Hit.** The global is not null. The site makes the object with
`fs_object_with_literal_values(values, shape, count)`. There are no key
comparisons and no table reads.

**Miss.** The site makes one call:
`fs_new_wide_literal(values, keys)`, where `keys` is an `$I32Array` of
the relocated key names.

- The helper follows the shape transitions for the keys. When all of them
  exist, it uses that shape.
- Otherwise it defines the properties one by one, as
  `fs_new_literal_slow` does.
- `fs_wide_literal_shape(object, count)` then returns the object's shape
  when it has exactly `count` keys with default attributes, and null
  otherwise. The site stores the result in its global.

Why this is sound:

- **Only this site writes its global.** It stores only the shape of an
  object it just made from exactly its keys, in order. A cached shape
  therefore always has those keys.
- **Shapes stay valid.** Shapes are immutable. Their ids are never
  recycled. A shape census does not invalidate a shape that something still
  holds (field-run caches already rely on this).
- **Prototypes.** `fs_object_with_literal_values` uses the current realm's
  `%Object.prototype%`, as the old hit path did.

The global uses the new-site naming and counter (`new_sites`), so existing
handling applies to it:

- a unit continues the runtime's numbering, so names never collide;
- REPL cells own their site caches;
- unit cache resets (`dynamic::unit_gc_caches`) clear it to null;
- tier-0 treats it as a site cache.

A census no longer has to empty a per-site cache. The site never reads
`$fs_literal_shapes`.

## Proven string bindings (`string_bindings`, `crates/wasm-runtime/src/oxc.rs`)

`oxc_string_chain` fuses a run of `+` into `fs_string_concat2` or
`fs_string_concat_parts` from the first operand that is certainly a string.
`s += x` takes `fs_string_concat2` when `x` is certainly a string.

Preact's `me + pe + ve` has no literal, so it called `add` twice:

```js
var fe = "<" + W;
fe = cond ? fe + " " + he : fe + " " + he + '="' + k(de + j) + '"';
var ve = "</" + W + ">", me = fe + ">";
return ... me + pe + ve;
```

A visitor collects the facts of a function and everything nested in it.
It runs the first time lowering asks about a name while that function is
on the stack, so functions with no identifier in a `+` chain or `+=` never
pay for it. Names are compared as text. A name is
a string binding when all of the following hold.

**One declaration.** The name has exactly one declaration. It declares a
plain identifier with an initializer, using `var`, `let` or `const`.

- The declaration is a statement of a statement list: a function body, a
  block or a `switch` case.
- Or it is the `var` of a `for` statement's initializer.
- Any other declaration of the name disqualifies it: a parameter, a
  `catch` parameter, a function or class name, a destructuring pattern, or
  a second declarator anywhere in nested code.

**Every reference after the declarator.** Every reference comes after the
declarator and inside its list (or its `for` statement).

- No reference may be inside a function declaration. Function declarations
  are hoisted, so they can be called earlier.
- So the declarator has run before any read. No read sees the `undefined` of
  a hoisted `var`.
- A `let` or `const` read before its declarator still throws its
  `ReferenceError`, because reads are lowered unchanged.

**Every write is a string.** The initializer and every write are
string-valued:

- `name = value`, where `value` is a literal, a template, `typeof`, a sum
  with a string operand, a conditional or logical expression of strings, a
  sequence or assignment ending in a string, or another string binding;
- `name += anything`, because a string plus anything is a string.

The set is the greatest fixed point: a name that fails the check is removed,
and the check repeats. An update (`++`, `-=`), a destructuring or `for-in`
target, or a logical assignment disqualifies the name.

**No dynamic scope.** The function and its nested code have no direct
`eval` and no `with`.

The frames live in a thread-local stack, pushed in `oxc_body_checked`.
Each holds the function and, once computed, its set. `string_valued`
consults every frame, because an outer function's proof covers every
reference inside its nested functions.

The analysis is skipped for these cases:

- **Bodies over 8 KiB of source.** Every enclosing function walks the same
  nested code, so module and bundle wrappers dominated the cost. Skipping
  them only forgoes the fast path for their own names; see compile cost
  below.

- **Script bodies and class field initializers.** Their code reads names of
  other environments.
- **Suspending functions.** `oxc_string_chain` already keeps `add` there.
- **Functions compiled lazily from their own source.** They do not see the
  outer facts.

Conversion order is unchanged. A part converts itself first when a later
part could observe the order. A proven binding needs no such conversion.

Results:

- `me + pe + ve` is one `fs_string_concat_parts(me, pe, ve)`;
- `S += F` and `n += e.slice(t, r)` call `fs_string_concat2` directly.

## Flat empty and character literals (`src/constant_strings.rs`)

The string pool replaces the `new_static_string` sites of the 512 literals
with the most sites by immutable globals. A pooled literal was always a
`$StaticString`: UTF-16 units in linear memory. Concatenation therefore
scanned the literal's width (`fs_text_kind` → `fs_memory_kind`) and narrowed
it unit by unit.

Now a pooled empty literal, or a one-unit ASCII literal, is a flat `$String`
where the value can be one:

- `$fs_constant_string_empty`, or `$fs_constant_string_ascii_{code}`;
- the character global is a view of the character pool's existing backing
  (`$fs_ascii_backing`), so it has no array of its own;
- literals at different offsets share one character global.

**Flat literals need a typed-use check.** Runtime functions take
`$StaticString` parameters, for example
`compare_string_range_and_static_string`. So the rewrite (`flat_use`)
follows the stack from the site, through plain pushes and calls of known
signature, to the value's consumer. The flat global is used only when the
consumer is one of these:

- a parameter, local or result of type `anyref` or `(ref null? $String)`;
- a `drop`;
- a `convert_static_string_to_string` call. That call is removed, because
  the value is already the dynamic primitive.

Every other site gets the literal's `$StaticString` global, which is made
only when some site needs it.

**Where it applies.** Flat literals apply to whole programs and runtimes.
They do not apply to separately compiled units, nor to relocatable code.

- A unit's tier-0 recipes read every `$fs_constant_string_*` global as a
  `$StaticString` (`tier0/recipes.rs`).
- The shared prefix keeps the globals out of a runtime's exports and unit
  manifests.
- Call inlining (`spec_inline`) reads globals with this prefix as
  constants.

## Rope threshold for `+` chains

No change was needed. `fs_string_concat_parts` already builds a flat string
in these cases:

- the result is short (under 64 units);
- a long text gets a short suffix appended. It then gets spare capacity.

A long prepend or join (`me + pe + ve` around a large `pe`) goes through
`fs_string_concat` one part at a time. That path keeps its ropes and their
depth bound. The response encoder (`fs_http_utf8_encode`) walks one-byte
ropes leaf by leaf.

## Rejected: a larger and flat pool

Two ideas were implemented and measured:

- raise the pool bound from 512 to 2048;
- pool every one-byte literal of up to 256 units as a flat `$String` view
  of chunked immutable backings (64 KiB in all, in 4 KiB
  `array.new_fixed` arrays).

Both regressed `/ssr` (instructions per request, one worker):

| pool | instructions/request |
| --- | --- |
| 512 static, flat empty and characters (shipped) | 3,141,975 |
| 2048 static | 3,196,941 |
| 512, of which the 200 with most sites flat | 3,151,008 |
| 512, all one-byte ones flat | 3,165,690 |
| 2048, all one-byte ones flat | 3,260,604 |

The pool bound itself was varied too, with flat empty and characters
(slots not shared):

| static slots | 0 | 128 | 256 | 512 | 768 |
| --- | --- | --- | --- | --- | --- |
| instructions/request | 3,105,639 | 3,104,156 | 3,117,879 | 3,141,975 | 3,150,126 |

**Why it regressed.** Wasmtime traces every reference-typed global at every
collection. In the profile of the 2048 flat pool, these three functions
together rose from 2.2% to 3.9% of instructions:

- `Global::wasmtime_ty`;
- `Global::trace_root`;
- `Global::definition`.

Marking (`Marker::drain`) and compaction (`slide_popcnt`) rose by another
2%, because they cover every pooled object. Each global costs about 24
instructions per request in this workload. Most pooled literals are the
runtime's rarely used messages, which do not save that much.

The bound therefore stays at 512. The flat empty and character literals
do not take pool slots: there are at most 129 of them, and a character's
static form previously took a slot.

**Recommendation.** The global root walk is a fixed cost per collection
for every program. It could be removed in one of two ways:

- skip immutable globals whose referents are permanent;
- or keep the pool in one immutable array, which is a single root. This
  would need `spec_inline` and tier-0 to read such an array's entries.

The sweep above also suggests that the static pool is net negative for this
allocation-heavy workload. Pooling by dynamic use rather than by site
count would need the same root fix, or profile feedback. It is not changed
here because compute workloads (Zoo) were tuned with the current pool.

## Measurements (2026-12-16)

**Setup.**

- One worker pinned to CPU 8 and `http-bench` to CPUs 9 and 10.
- The metric is `perf stat -e instructions:u,cycles:u` over 2 s of
  single-connection load, divided by the requests served.
- Each value is the median of 3 runs.
- The `/ssr?category=compute` body (3,489 bytes) is byte-identical at every
  step (SHA-256 prefix `f30214fb1421e58a`).

| step | instructions/request | change |
| --- | --- | --- |
| base (78fa5a778) | 3,209,280 | |
| per-site wide literal shapes | 3,181,654 | −0.9% |
| proven string bindings | 3,159,677 | −0.7% |
| flat empty and character literals | 3,141,975 | −0.6% |
| total | | −2.1% |

A final interleaved rerun of the shipped build (base, final, base, final)
gave 3,208,752 and 3,204,693 for the base and 3,142,855 and 3,142,355 for
the final build (−2.0%). `/fixed`, which does not reach these paths, stayed
between 156.8k and 157.0k in both. Cycles per request ranged from 0.97M to
1.26M with a busy host; that spread is noise and shows no cycle effect
either way.

**Size** of the SSR server, base → final:

- Wasm: 1,324,756 → 1,322,569 bytes;
- native code: 7,420,960 → 7,423,865 bytes;
- whole `offscript compile --runtime http` output: 131,452,405 →
  131,784,197 bytes (+0.25%).

**Compile cost.** `scripts/perf-gate.py` against the base CLI passed. Zoo
instructions and scores are unchanged within noise (splay −0.9%
instructions), Wasm output is within ±0.2%, and compile peak RSS is 0% to
2% lower. Compile instructions rose 0.4% to 0.7%, all from the string
binding proof.

The first version proved every function eagerly and cost 2.3% (+86M
instructions for `minimal`, whose output it did not change). It walked
345 KB of source in 131 proofs, because every enclosing function walks the
same nested code. Three changes brought it to +0.6%:

| version (`compile` to `.wasm`, empty cache, CPU 8) | `minimal` compile instructions |
| --- | --- |
| base | 3,406.5M |
| eager proof | 3,492.4M |
| names borrowed from the source instead of copied | 3,481.4M |
| proof computed on the first query only | 3,470.8M |
| bodies over 8 KiB skipped (shipped) | 3,431.3M |

A 2 KiB bound lost a third of the `/ssr` gain (3,170,064); 8 KiB kept all
of it (3,142,681).
