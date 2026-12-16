// A strict function that reads `arguments.length` and passes `arguments`
// on only on some paths (Preact's createElement: `arguments.length > 3 ?
// slice.call(arguments, 2) : c`) creates the object on that path only
// (call_arguments::elide_arguments_object), and takes the scalar entry
// even though it has a self tail call guard with five operands.

const out = [];
const slice = [].slice;

function vnode(type, props, key, ref, original) {
  "use strict";
  return { type, props, key, ref, original };
}
function h(type, props, child) {
  "use strict";
  let key;
  const normalized = {};
  for (const name in props) {
    if (name === "key") key = props[name];
    else normalized[name] = props[name];
  }
  if (arguments.length > 2) {
    normalized.children = arguments.length > 3 ? slice.call(arguments, 2) : child;
  }
  return vnode(type, normalized, key, undefined, null);
}
for (let i = 0; i < 3; i++) {
  out.push(JSON.stringify(h("div")));
  out.push(JSON.stringify(h("div", null)));
  out.push(JSON.stringify(h("div", { key: "k", a: 1 }, "x")));
  out.push(JSON.stringify(h("div", null, "a", "b")));
  out.push(JSON.stringify(h("div", null, "a", "b", "c", "d")));
}

// The object exists once: every later use is the same object, and length
// and element reads after it see the object's own changes.
function same(x) {
  "use strict";
  if (x) {
    const a = arguments;
    const b = arguments;
    return (a === b) + ":" + arguments.length;
  }
  return arguments.length;
}
out.push(same(0, 1, 2), same(1, 1, 2), same(1));

function grow(x) {
  "use strict";
  if (x > 0) {
    Array.prototype.push.call(arguments, "pushed");
    return arguments.length + ":" + arguments[arguments.length - 1] + ":" + arguments[0];
  }
  return arguments.length + ":" + arguments[1];
}
out.push(grow(1, 2), grow(0, 2), grow(3));

function write(a) {
  "use strict";
  if (a) arguments[0] = "changed";
  return a + ":" + arguments[0] + ":" + arguments.length;
}
out.push(write(1), write(0));

function shrink() {
  "use strict";
  if (arguments.length > 1) {
    Object.defineProperty(arguments, "length", { value: 1 });
  }
  return arguments.length + ":" + arguments[1];
}
out.push(shrink(5, 6, 7), shrink(5));

// The object is an unmapped arguments object with the call's values.
function inspect(a, b) {
  "use strict";
  if (arguments.length > 1) {
    const args = arguments;
    let threw = false;
    try { args.callee; } catch (e) { threw = e instanceof TypeError; }
    return Object.prototype.toString.call(args) + ":" + threw + ":" + [...args].join(",") + ":" +
      Object.keys(args).join(",") + ":" + Array.isArray(args);
  }
  return "short:" + a;
}
out.push(inspect(1), inspect(1, 2, 3));

// Sloppy functions without parameters also elide it; callee stays right.
function sloppy() {
  if (arguments.length > 1) return arguments.callee === sloppy;
  return arguments.length;
}
out.push(sloppy(), sloppy(1), sloppy(1, 2));

// Self tail calls with more than four operands, and with fewer, from the
// scalar entry.
function countdown(n, a, b, c) {
  "use strict";
  if (n > 0 && arguments.length > 3) return countdown(n - 1, a, b, c, "extra");
  if (n > 0) return countdown(n - 1, a, b, c);
  return n + ":" + arguments.length + ":" + (arguments.length > 4 ? slice.call(arguments, 4) : "-");
}
out.push(countdown(3, 1, 2, 3), countdown(2, 1), countdown(1, 1, 2, 3, 4, 5));
function deep(n) {
  "use strict";
  if (n === 0) return arguments.length;
  if (arguments.length > 1) return deep(n - 1, 1, 2, 3, 4);
  return deep(n - 1, 1, 2, 3, 4, 5);
}
out.push(deep(20000), deep(20001, 0));

// Callbacks of array methods and apply.
out.push([1, 2, 3].map(function (x) {
  "use strict";
  return arguments.length > 2 ? slice.call(arguments, 1).length : x;
}).join(","));
out.push(h.apply(null, ["p", null, "a", "b", "c"]).props.children.join(""));
out.push(h.call(null, "p", null, "only").props.children);

console.log(out.join("\n"));
