// Regression tests for Leap F2 lazy `arguments` materialization
// (call_arguments::elide_arguments_object): reads that skip the eager
// ArgumentsObject must still see the original values and callee after
// nested calls, natives that reuse their argument buffers, and suspension.

const out = [];

// A generator reads `arguments` after `yield`, while its caller has since
// called natives and other functions with different argument lists.
function* gen() {
  "use strict";
  yield 0;
  let s = 0;
  for (let i = 0; i < arguments.length; i++) s += arguments[i];
  yield s;
  yield arguments.length;
  yield arguments[1];
}
const it = gen(10, 20, 30);
it.next();
[7, 8, 9].map(function (a, b) { return a + b; });
Math.max(100, 200, 300);
(function (x) { return x; })(1000, 2000, 3000);
out.push(it.next().value, it.next().value, it.next().value);

// The same across `await`.
async function asyncArgs() {
  await null;
  let s = 0;
  let i = 0;
  while (i < arguments.length) {
    s += arguments[i];
    i++;
  }
  return s + ":" + arguments[0];
}
const pending = asyncArgs(1, 2, 3);
[4, 5, 6].forEach(function (q) { return q; });
Math.min(500, 600, 700);

// A sloppy function whose arguments object is only created by an
// out-of-bounds read after a nested call: a prototype getter must still
// see this function as `callee` and the original elements. No formals, so
// the object is unmapped apart from its callee.
function sloppyCallee() {
  function other(x, y, z) { return x + y + z; }
  other(9, 9, 9);
  let r;
  let i = 0;
  while (i < 1) {
    r = arguments[7];
    i++;
  }
  return r + "/" + arguments.length + "/" + arguments[0];
}
Object.defineProperty(Object.prototype, 7, {
  configurable: true,
  get() {
    return (this.callee === sloppyCallee ? "callee-ok" : "callee-BAD") + ":" + this[1];
  },
});
try {
  console.log(sloppyCallee(1, 2));
} finally {
  delete Object.prototype[7];
}

pending.then((value) => {
  out.push(value);
  console.log(out.join(","));
});
