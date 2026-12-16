# `RegExp.prototype.test` intrinsic, negated classes, and for-in adds

Three guarded fast paths for code like Preact's renderer and `createElement`.
Each one declines to the earlier general path whenever its guard fails, so
observable behavior is unchanged.

## `test` as a call-site intrinsic (`src/intrinsics.rs`)

`receiver.test(a0)` now lowers to `fs_intrinsic_test_1(callee, receiver, a0)`
like the other entries in `crates/wasm-runtime/src/intrinsics.rs`. The callee
must be a Function whose code index is `$RegExp_test`, so a replaced, wrapped
or bound method, or any other object's `test`, takes the ordinary call.

The fast path (`regexp_test`) answers only where `RegExp_test`'s own fast path
would answer, and with the same checks:

- the subject is a String, so `ToString` runs no code;
- the receiver is a RegExp that is neither global nor sticky, and its record
  already holds a classified set in `names`;
- its only own property is `lastIndex`, and that holds a Number.
  `RegExpBuiltinExec` always runs `ToLength(Get(R, "lastIndex"))`, even for a
  non-global, non-sticky RegExp. That step can run code only when the value
  is an object, such as one with `valueOf`, and such a value takes the call;
- its prototype is the intrinsic `%RegExp.prototype%`, with the pinned
  original `exec` (`fs_regexp_pinned_cell_intact(0)`), so `RegExpExec`
  would call the built-in `exec`.

When every check holds, the helper calls `fs_regex_ascii_scan` directly and
returns the boolean as an `i31`. It never enters `fs_call_scalar1`,
`fs_call_scalar_flip` (which sets up a `try` region) or the indirect table
call. A scan result of -1, from an anchored filter that cannot decide, makes
the ordinary call too.

The body is inlined into the helper rather than calling a separate function.
That saved about 30 k instructions per SSR request (3.609 M down to 3.579 M).
The helper is lowered only in a module that has `fs_regex_ascii_scan`,
`fs_regexp_pinned_cell_intact`, `$fs_regexp_prototype` and the `lastIndex`
key. Every other module keeps the stub, which makes the scalar call.

## Negated and `/i` single classes (`src/ecmascript/regexp.rs`)

`fs_regexp_fast_class` used to take only positive classes, and bailed out on
`i`. It now also takes:

- **Negated classes.** `[^...]` is parsed as the positive set and then
  complemented over 0..127. These classes always use the 5-word form. Word 4
  is a pair of flags:
  - bit 0: `\s` is in the class;
  - bit 1: the class is negated.

  A unit at or above 0x80 matches when (bit 0 and it is white space) xor
  bit 1. Without `\s`, every non-ASCII unit therefore matches a negated
  class. With `u`, scanning code units still gives the right answer: a
  supplementary code point's surrogates are non-ASCII and not white space,
  exactly like the code point itself.
- **`i` without `u`.** Both cases of every ASCII letter join the set before
  any negation. Without `u`, Canonicalize never maps a unit at or above 0x80
  to ASCII, or ASCII to such a unit. `iu` still goes to the engine, because
  U+017F and U+212A fold to `s` and `k`. Anchored filters still leave `i` to
  the engine.

Positive classes of literals, ranges, `\d` and `\w` keep the runtime's 4-word
set. Preact's `/["&<]/` was already that form: it was scanned without the
engine before this change too. Its remaining cost was the call protocol,
which the intrinsic removes.

## for-in adds into alternating layouts (`src/string_lengths.rs`)

Preact's `createElement` copies props as follows:

```js
var e = {};
for (o in u) "key" == o ? i = u[o] : "ref" == o ? r = u[o] : e[o] = u[o];
```

The inline enumerated store (`fs_write_enumerated`'s add path) used to accept
only the empty shape's most recent child (`$transition`). JSX alternates
`className`, `category`, `item` and other keys, so that one child kept
missing. Each such add went through `fs_append_enumerated`,
`fs_terminal_lacks`, `fs_property_transition_flags` and `fs_compact_append`.

On a `$transition` miss, the add now probes the shared transition table that
`fs_property_transition_flags` already maintains (`fs_property_shape_hints`).
That table is keyed by parent id, key and flags, and holds every registered
child. The probe:

- uses the same slot function as the table;
- looks at no more than four slots;
- requires a child with the default data attributes whose `parent` is the
  receiver's shape.

The rest of the add is unchanged:

- the non-extensible check (identity sign);
- the terminal-miss proof against inherited setters, read-only properties and
  watched prototypes, checked against the watch epoch;
- the array-index name check;
- value growth;
- `fs_watch_bump` for watched maps.

A probe miss takes the runtime path, which creates the child. The table is
existing runtime state: it is bounded by `FS_SHAPE_LIMIT` and cleared by the
shape census. The probe adds no memory.

## Polymorphic named add sites (`src/lookups.rs`)

No change was needed. A store such as `e.children = ...` that sees several
receiver shapes already took the shared-record add, through `general_add` and
then `fs_set_property_add_general`. That add probes the same transition table
when the parent's `$transition` belongs to another key.

In the SSR profile after this change, these are each 0.00% of user
instructions:

- `fs_set_compact_miss`;
- `fs_property_transition_flags`;
- `fs_compact_append`.

`fs_set_property_add_general` itself is 0.4%, and all of that is its hit
path.

## Measurements

All numbers are `perf stat -e instructions:u` on the server process, per
request:

- unbundled Hono 4.13, Zod 3.25 and Preact 10;
- a single worker, pinned to CPU 10;
- `http-bench` client with concurrency 1, pinned to CPUs 26 and 27;
- the median of three 2-second windows.

| Path                    | Before    | After     | Change |
| ----------------------- | --------: | --------: | -----: |
| `/ssr?category=compute` | 3 709 193 | 3 578 760 | -3.5 % |
| `/json`                 |   350 758 |   350 366 |  -0.1 % |
| `/fixed`                |   165 523 |   165 689 |  +0.1 % |

The `/json` and `/fixed` changes are within run-to-run noise.

The 3 487-byte SSR body and the JSON body are byte-identical before and
after.

In the SSR profile, the following no longer appear:

- `fs_scalar_body_RegExp_test`;
- the `test` share of `fs_call_scalar1` and `fs_call_scalar_flip`;
- `fs_append_enumerated`;
- `fs_compact_append`;
- `fs_property_transition_flags`.

The guards and the inlined pinned-cell check now cost about 1 % of SSR
instructions, in `fs_intrinsic_test_1`.

## Remaining costs

- **Pinned-cell check on every `test`.** `fs_regexp_pinned_cell_intact(0)`
  runs on every call. A protector bit that writes to `%RegExp.prototype%`
  clear would remove about a dozen loads per call.
- **Megamorphic named reads.** `fs_read_named_property_miss` and
  `fs_read_compact_miss` are each about 0.6–0.8 % of SSR instructions. They
  come from reads of props objects that have more layouts than a read site's
  primary and two secondary entries can hold.
