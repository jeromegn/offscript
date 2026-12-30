"use strict";
// A strict function whose self tail calls pass more arguments than it has
// parameters: only their number can be observed.
const log = [];
const note = (value) => (log.push(value), value);

function parse(a, b, c, d) {
  if (a === 0) return [b, c, d].join("/");
  return parse(a - 1, d, b, c, note(a), a * 2);
}
console.log(parse(3, "x", "y", "z"), log.join());

// The React decoder's shape: a named expression inside a closure.
function reviver(root) {
  return (function walk(holder, value, key, path, extra) {
    if (typeof value === "string") return value + ":" + key;
    if (Array.isArray(value)) {
      for (let i = 0; i < value.length; i++) value[i] = walk(value, value[i], String(i), path + "." + i, root, 1);
      return value;
    }
    if (value && typeof value === "object") {
      for (const name in value) value[name] = walk(value, value[name], name, path + "." + name, root, 2);
    }
    return value;
  })(root, root.value, "", "$", 0);
}
console.log(JSON.stringify(reviver({ value: { a: "s", b: ["t", { c: "u" }], d: 5 } })));

function counted(a, b) {
  if (arguments.length !== 2) return arguments.length + "|" + a + "|" + b;
  return counted(b, a, 1, 2, 3);
}
console.log(counted(1, 2));

function defaults(a, b = a + 1, c = b + 1, d = c + 1) {
  if (a > 2) return [a, b, c, d].join();
  return defaults(a + 1, undefined, undefined, undefined, a, a);
}
console.log(defaults(0));

function rest(a, ...others) {
  if (a === 0) return others.length + ":" + others.join();
  return rest(a - 1, ...others, a);
}
console.log(rest(6, "p"));
function restPlain(a, ...others) {
  if (a === 0) return others.length + ":" + others.join();
  return restPlain(a - 1, a, "q", "r", "s", "t", "u");
}
console.log(restPlain(2, "p"));

function forwards(a, b, c, d) {
  if (a === 0) return Math.max.apply(null, arguments);
  return forwards(a - 1, b, c, d, 40 + a, 50 + a);
}
console.log(forwards(2, 1, 2, 3));

function method(a, b, c, d) {
  if (a === 0) return `${this === undefined ? "none" : this.name} ${b}${c}${d}`;
  return method(a - 1, c, d, b, this, a);
}
console.log(method.call({ name: "receiver" }, 0, 1, 2, 3), method(2, 1, 2, 3));

function depth(n, a, b, c) {
  if (n === 0) return a + b + c;
  return depth(n - 1, a + 1, b, c, n, n, n);
}
let total = 0;
for (let i = 0; i < 2000; i++) total += depth(i % 40, 1, 2, 3);
console.log(total);
