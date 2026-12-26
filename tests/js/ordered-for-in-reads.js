"use strict";

function check(result, expected, label) {
  if (!Object.is(result, expected)) throw new Error(label + " expected " + expected + " got " + result);
}

function sum(obj, start) {
  let value = start;
  for (const name in obj) value += obj[name];
  return value;
}
function report(obj) {
  var k = "initial", total = 0;
  for (k in obj) total += obj[k];
  return k + "/" + total;
}
function product(obj) {
  let total = 1;
  for (let k in obj) total *= obj[k];
  return total;
}
function subtract(obj, start) {
  let value = start;
  for (const k in obj) value -= obj[k];
  return value;
}
function divide(obj, start) {
  let value = start;
  for (const k in obj) value /= obj[k];
  return value;
}
function visit(obj, callback) {
  let seen = "";
  for (let k in obj) {
    const value = obj[k];
    seen = seen + k + ":" + value + ",";
    callback(obj, k);
    k = "changed";
  }
  return seen;
}
function changeReceiver(obj, replacement) {
  let seen = "";
  for (const k in obj) {
    const v = obj[k];
    seen += v;
    obj = replacement;
  }
  return seen;
}
function changeKey(obj) {
  let seen = "";
  for (let k in obj) { k = "b"; seen += obj[k]; }
  return seen;
}
function escape(obj) {
  const callback = () => obj.b;
  let total = 0;
  for (const k in obj) {
    const value = obj[k];
    if (k === "a") obj.b = 18;
    total += value;
  }
  return callback() + "/" + total;
}
function captured(obj, change) {
  const get = () => obj;
  const replace = value => { obj = value; };
  let result = "";
  for (const k in obj) {
    const value = obj[k];
    result += value;
    if (k === "a") change(get, replace);
  }
  return result;
}
function nested(obj) {
  let result = "";
  for (const name in obj) {
    const row = obj[name];
    for (const k in row) {
      const value = row[k];
      if (k === "skip") continue;
      if (k === "end") break;
      result += name + "." + k + "=" + value + ";";
    }
  }
  return result;
}
function noop() {}

const sym = Symbol("hidden");
const plain = {a:1, b:2, c:3, [sym]:999};
for (let i = 0; i < 20; i++) {
  check(report(plain), "c/6", "final key");
  check(visit(plain, noop), "a:1,b:2,c:3,", "ordinary values");
}
check(subtract(plain, 8), 2, "subtraction");
check(divide(plain, 24), 4, "division");
check(divide({x:1,y:-0}, 2), -Infinity, "division by signed zero");
check(sum({}, -0), -0, "empty reduction");
check(report({}), "initial/0", "empty");
check(report(null), "initial/0", "null");
check(sum(undefined, -0), -0, "undefined");
check(sum({a:-0, b:-0}, -0), -0, "signed zero");
check(sum({a:12, b:1.5}, 0), 13.5, "fraction");
check(product({a:-0, b:5}), -0, "zero product");
check(sum({a:Infinity, b:-Infinity}, 0), NaN, "infinite");
check(sum({a:3n, b:5n}, 2n), 10n, "bigint");
check(sum({a:1,b:2,c:"x"}, 0), "3x", "string fallback");
check(sum({a:1e20, 2:-1e20, 1:3}, 0), 0, "index order rounds");
check(report({a:1, 8:2, 5:3}), "a/6", "index order");
check(visit({"2":"two","0":"zero",plain:"text"}, noop), "0:zero,2:two,plain:text,", "sorted");
check(visit({"":1, "01":2, "_":3}, noop), ":1,01:2,_:3,", "ordinary spellings");
check(visit({"€":4, "Æ":5}, noop), "€:4,Æ:5,", "wide");
check(changeReceiver(plain, {b:7,c:8}), "178", "local reassigned");
check(changeKey({a:1,b:2}), "22", "key reassigned");

function fresh() { return {a:1,b:2,c:3}; }
check(visit(fresh(), (o, k) => {
  if (k === "a") { o.b = 99; delete o.c; o.d = 7; }
}), "a:1,b:99,", "mutate");
check(visit(fresh(), (o, k) => {
  if (k === "a") Object.defineProperty(o, "b", { get() { return this.c + 5; } });
}), "a:1,b:8,c:3,", "data to getter");
check(visit(fresh(), (o, k) => {
  if (k === "a") { for (let i=0; i < 96; i++) o["dynamic"+i] = i; o.b = 17; }
}), "a:1,b:17,c:3,", "dictionary");
for (let i=0; i<3; i++) {
  check(captured(fresh(), (get, replace) => replace({b:7,c:8})), "178", "closure replaces source");
  check(captured(fresh(), get => { get().b = 4; }), "143", "closure changes slot");
  check(escape(fresh()), "18/22", "captured source");
  check(nested({a:{x:1,skip:2,z:3}, b:{x:4,end:5,z:6}}),
        "a.x=1;a.z=3;b.x=4;", "nested cursor");
}
const proto = {x:3};
const child = Object.create(proto);
child.a = 1;
Object.defineProperty(child, "b", { value: 200, enumerable:false });
check(report(child), "x/4", "prototype");
const descriptor = fresh();
Object.defineProperty(descriptor, "b", { value:200, enumerable:false });
check(sum(descriptor, 0), 4, "hidden descriptor");

let calls = 0;
const mixed = {a:1, b:2, c:{ valueOf(){ calls++; mixed.d=11; return 3; } }, d:4};
check(sum(mixed, 0), 17, "coercion after prefix");
check(calls, 1, "coercion once");
let gets = "";
const proxy = new Proxy({a:1,b:2}, {
  ownKeys() { gets += "keys"; return ["b", "a"]; },
  get(o,k) { gets += k; return o[k]; }
});
check(report(proxy), "a/3", "proxy");
check(gets, "keysba", "proxy count");
let thrown;
try { sum({a:1, get b() { throw 9; }}, 0); } catch (err) { thrown = err; }
check(thrown, 9, "getter throw");
print("ok");
