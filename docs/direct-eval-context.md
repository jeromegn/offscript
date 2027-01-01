# What eval code and constructors take from their caller

Notes for compiler and runtime work on direct `eval`, tagged templates in
dynamic code, and errors of `[[Construct]]` between realms.

## Private names

```js
class C {
  #x = 1;
  read(code) { return eval(code); }
}
new C().read('this.#x');        // 1
new C().read('this.#missing');  // SyntaxError, before any of the code runs
```

Private environments already live on the scope chain that eval code runs in.
It only needs to know where: how many classes out, and which slot.

Each direct eval call site passes its classes' private names as static text,
a name per line in slot order with an empty line between classes, outermost
first (`push_private_frame` and `private_frames` in
`crates/wasm-runtime/src/lib.rs`). A class without private names has no
environment and is left out.

Eval code is first parsed without those names. It is parsed again with them
only if that fails and the source has a `#`, and then compiled as a whole
unit. So code that names no private element of its caller costs nothing more,
and a class without a direct eval carries no text.

## Calls through the name `eval`

Only `%eval%` evaluates source. When a strict function returns `eval(...)` and
`eval` is that function itself, the call is an ordinary self tail call and
reuses the frame. Compiled code tests this at tail position. The interpreter
tests it behind a flag (`EVAL_TAIL`) that only such returns have.

## Template objects

A template object belongs to one evaluation of its source text. Dynamic code
that may contain a tagged template is therefore never reused for a second
evaluation (`may_tag_templates`). Code without a backtick is decided without
parsing, and untagged templates are still reused.

Each evaluation of tagged code costs as much as a source never seen before.
Keep a function from `new Function` instead of evaluating such text in a loop.

## Code of only comments

Eval code of only white space and complete comments returns `undefined`
without compiling. It may contain lone surrogates.

## Errors of derived constructors

`[[Construct]]` checks a derived constructor's result after the caller's
context is running again. Returning a primitive, or never calling `super()`,
throws an error of the realm that did the constructing:

```js
const C = other.eval('(class extends Object { constructor() {} })');
new C();     // ReferenceError of this realm, not of `other`
```

`this` before `super()` inside the body still throws in the constructor's
realm. The call that switches realms records its constructor and its caller
(`fs_cross_construct`). The record is read only when such an error is thrown,
and calls within a realm never write it.

## Still unsupported

- `eval('super()')` in a derived constructor throws a ReferenceError.
- In the interpreter, a private name in a computed class key
  (`class { #f; [#f in o]() {} }`) is rejected. Compiled code accepts it.
