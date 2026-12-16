# RegExp prefilters and lazy `arguments`

This document covers fast paths in three areas that Preact SSR uses heavily:

- `RegExp.prototype.test` on character classes and anchored alternations;
- variadic functions that read `arguments`;
- `Array.isArray` called through an alias.

Each fast path is guarded. When the guard does not match, execution takes the
original general path, so observable semantics are unchanged.

## RegExp word-array shapes (`src/ecmascript/regexp.rs`)

The runtime already had an ASCII-class matcher.
`fs_regexp_ascii_class(record)` caches a 4-word `I32Array` (a 128-bit ASCII
set) in `RegExpRecord.names`, and `fs_regex_ascii_scan` scans for it without
entering the regress engine. This module adds a prelude to both functions that
recognizes two more pattern shapes. They are told apart by the array length.

- **Class with `\s` or `\0` (5 words).**
  - Covers a single positive class such as `/[\s\n\\/='"\0<>]/`, with ranges,
    `\d`, `\w`, `\s`, control escapes, `\0`, and `\b` inside the class.
  - Word 4 marks that the class contains `\s`. For non-ASCII subject units,
    the scan then checks the Unicode white-space list
    (`fs_regexp_space_unit`) instead of giving up.
  - Rope subjects are flattened once.
  - The `i` and `v` flags bail out. Any unsupported escape or syntax makes
    `fs_regexp_fast_class` return null, so the original classifier runs.
- **`^`-anchored alternation (6 + 4·n words).**
  - Covers patterns such as `/^(xlink|xmlns|xml)([A-Z])/` and
    `/^(?:accessK|autoF|...)/`.
  - Stored data:
    - the set of possible first code units;
    - for each of those units, the set of possible second units (all ones when
      unknown);
    - the record's capturing-group count, set in `record.groups`.
  - The scan rejects a subject whose first two units cannot start a match.
    That is the common case: in Preact this is almost every attribute name.
    Otherwise it returns -1, and the regress engine decides.
  - It is a filter, not a matcher, so captures, `lastIndex`, and `exec`
    results are unchanged.
  - The `m`, `i` and `v` flags and named groups are not handled.

Measured on Hono + Zod + Preact `/ssr?category=compute`, with the bare scan
loop:

| Pattern                     | Before | After |
| --------------------------- | -----: | ----: |
| `f` (class with `\s`/`\0`)  |  6418  |  5217 |
| `p` (`^` alternation)       |  6275  |  5162 |
| `h` (`^` alternation)       |  7646  |  5894 |

Units are user-space instructions per iteration in a module-level loop.
`fs_regex_load_subject` and the regress engine no longer appear in the SSR
profile.

## Lazy unmapped `arguments` (`src/call_arguments.rs`)

`elide_arguments_object` used to give up when the `arguments` local escaped
anywhere, for example into `slice.call(arguments, 2)`. It now accepts an
escape that sits only inside a conditional arm.

- The object is materialized at that use (`materialize_args`).
- Indexed and `.length` reads elsewhere stay lazy and use the guarded form.
- An unconditional escape still keeps the eager object.

`specialize_variadic_js` also builds scalar bodies for functions that contain
self tail calls. The oxc front end adds such calls through its strict
self-tail-call guard. The vector body remains the entry point, so remaining
vector self calls stay valid. Self calls with at most four operands are
rewritten to call the scalar body directly.

Effect: Preact's `h(type, props, children)` now runs on the scalar call ABI.
It allocates an `arguments` array only when it receives more than three
arguments.

## `Array.isArray` entry (`src/call_arguments.rs`)

`lower` adds a short decision prelude to `fs_scalar_body_Array_isArray`.

| Argument                                                          | Result               |
| ----------------------------------------------------------------- | -------------------- |
| Plain `Array` with no metadata                                    | `true`               |
| Ordinary object that is not a Proxy and is not `Array.prototype`  | `false`              |
| Primitive                                                         | `false`              |
| Anything else, such as a Proxy or a revoked Proxy                 | original body        |

The general body therefore still handles Proxy targets and the revoked-Proxy
`TypeError`.

## Overall

SSR request cost dropped from about 5.55M to about 5.29M `instructions:u`
(−4.7%). The server was a single worker pinned to one CPU. `/json` and
`/fixed` did not change.

Remaining costs:

- `slice.call(arguments, k)` still materializes the array on the calls that
  take that arm;
- `RegExp_test` still has its scalar-body dispatch overhead.
