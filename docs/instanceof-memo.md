# `instanceof` memo

`value instanceof C` first looks for a `Symbol.hasInstance` method on `C` and
its parents, then reads `C.prototype`, then walks the prototype chain of
`value`. The first step gives the same answer until a program does something
unusual, and so does the second for a class or a built-in. The runtime does
them once per constructor and remembers the result. The chain of `value` is
walked every time.

This is part of the operator itself. It works the same in the interpreter and
in compiled code, and there is no switch.

## When a result is remembered

- `C` is an ordinary function or class of the running realm, not a Proxy and
  not bound.
- Its parents are plain functions up to `Function.prototype`, and none has its
  own `Symbol.hasInstance`. Each already has a property map. A function gets
  one when something first looks at its properties.
- `C.prototype` is an ordinary object in a data property of `C` itself.

If that property is neither writable nor configurable, as in classes and
built-ins, the object itself is remembered. Otherwise, as in an ordinary
`function`, only the position of the property is. Each check then reads the
current value there, after confirming that the position still holds a property
named `prototype`. Assigning `C.prototype` therefore invalidates nothing. If the
property has moved or gone, or its value is not an ordinary object, that check
takes the usual steps, which remember the new position.

Everything else takes the usual steps. Getters run as before, and
each Proxy on the chain of `value` is asked once.

## Invalidation

All remembered results carry one number, the hook epoch. It changes, and every
constructor is checked again on its next use, when

- any object gains a `Symbol.hasInstance` property, or
- the prototype of a remembered constructor, or of one of its parents, changes.

Remembering a constructor marks its parents, so giving a parent to any other
function costs nothing here. A mark is never removed. A program that keeps
moving a marked function gets no benefit. After about a billion changes the
runtime stops remembering.

## Memory

The memo uses two fields that every function's property map already has, and
one global. There is no table and nothing is allocated. It refers only to the
function's own permanent `prototype`, so it keeps nothing else alive. A position
is a small integer and refers to nothing.

In a function's map the second field, `value`, is set whenever the first,
`own_prototype`, is. The first is then the function's `prototype` property, or
its position as an `i31`, and not its parent. Code that reads either field of a
map must know whose map it is.
