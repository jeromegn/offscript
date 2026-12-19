"use strict";

function same(actual, expected, label) {
  if (!Object.is(actual, expected)) throw new Error(label + " expected " + expected + " got " + actual);
}
function throws(fn, label) {
  let threw = false;
  try { fn(); } catch (error) { threw = error instanceof TypeError; }
  same(threw, true, label);
}
function verify(result, initial) {
  same(Object.keys(result).join(), "2,4,a,b,c,01,d", "own key order");
  same(Object.values(result).join(), "two,four," + initial + ",22,33,zero,44", "live values");
}
for (let i = 0; i < 16; i++) {
  const left = {a:i, b:2, 4:"four", c:3};
  const right = {c:33, 2:"two", "01":"zero", b:22, d:44};
  const assigned = Object.assign({}, left, right);
  const spread = {...left, ...right};
  verify(assigned, i);
  verify(spread, i);
  assigned.d = -1;
  spread.a = -1;
  same(left.a, i, "independent prefix");
  same(right.d, 44, "independent suffix");
  same(Object.assign(left, left), left, "self");
  const copy = {a:4, b:8, 4:false, c:9};
  same(Object.assign(copy, left), copy, "same layout");
  same(copy.a, i, "same layout values");
  same(copy[4], "four", "index values");
  same(Object.assign(left, right), left, "target identity");
  verify(left, i);
}
const sym = Symbol("s");
const symbols = {a:1, [sym]:42};
same(Object.assign({}, symbols)[sym], 42, "assign symbol");
same(({...symbols})[sym], 42, "spread symbol");
const hidden = {yes:2};
Object.defineProperty(hidden,"no",{value:4});
same("no" in Object.assign({},hidden), false, "hidden descriptor");
same("no" in {...hidden}, false, "hidden spread");
const parent = Object.create(null);
const data = {x:1,y:2,z:3};
for (let i=0; i<10; i++) {
  same(Object.assign(Object.create(parent), data).y, 2, "terminal watch");
}
const otherParent = Object.create(null);
let otherWrites = 0;
Object.defineProperty(otherParent, "x", {set(v) {otherWrites += v;}});
Object.assign(Object.create(otherParent), data);
same(otherWrites, 1, "different parent identity");
let log = "";
Object.defineProperty(parent,"x",{configurable:true,set(v) {
  log += "x" + v;
  data.y = 9;
  delete data.z;
}});
const changed = Object.assign(Object.create(parent), data);
same(log, "x1", "inherited setter once");
same(Object.keys(changed).join(), "y", "setter invalidation");
same(changed.y, 9, "later changed value");
Object.defineProperty(parent,"x",{configurable:true,value:0,writable:false});
const partial = Object.create(parent);
throws(() => Object.assign(partial, {y:4,x:1,z:3}), "readonly inherited");
same(Object.keys(partial).join(), "y", "partial writes");
const closed = Object.preventExtensions({x:0});
throws(() => Object.assign(closed, {x:5,y:6}), "not extensible");
same(closed.x, 5, "earlier store");
const proto = {inherited:1};
const special = {["__proto__"]:proto, after:true};
const delegated = Object.assign({}, special);
same(Object.getPrototypeOf(delegated), proto, "legacy setter");
same(delegated.inherited, 1, "inherited value");
const own = {...special};
same(Object.getPrototypeOf(own), Object.prototype, "spread prototype");
same(Object.hasOwn(own, "__proto__"), true, "spread own data");
same(own.__proto__, proto, "spread data");
let gets = 0;
const changing = {
  get a() {
    gets++;
    this.b = 7;
    delete this.c;
    this.d = "later";
    return 1;
  }, b:2, c:3
};
const snapshot = Object.assign({}, changing);
same(gets, 1, "getter once");
same(Object.keys(snapshot).join(), "a,b", "getter deletion");
same(snapshot.b, 7, "getter update");
let traps = "";
const source = new Proxy({a:1,b:2}, {
  ownKeys() { traps += "k"; return ["b","a"]; },
  getOwnPropertyDescriptor(t,k) {traps += "d"+k;return Object.getOwnPropertyDescriptor(t,k);},
  get(t,k) {traps += "g"+k;return t[k];}
});
const receiver = new Proxy({}, {set(t,k,v) {traps += "s"+k;t[k]=v;return true;}});
Object.assign(receiver, source);
same(traps, "kdbgbsbdagasa", "proxy sequence");
same(Object.keys(receiver).join(), "b,a", "proxy order");
const terminal = Object.create(null);
const input = {add:1,other:2};
for (let i=0; i<8; i++) Object.assign(Object.create(terminal), input);
let inheritedWrites = 0;
Object.setPrototypeOf(terminal, {set add(v) {inheritedWrites += v;}});
Object.assign(Object.create(terminal), input);
same(inheritedWrites, 1, "prototype chain changed");
const one = {a:1,b:2,c:3};
const {b, ...rest} = one;
same(Object.keys(rest).join(), "a,c", "excluded key");
for (const key of ["b","a","c","absent","a","b"]) {
  const {[key]:discard, ...tail} = one;
  same(discard,one[key],"destructure value");
  same(Object.keys(tail).join(),Object.keys(one).filter(k=>k!==key).join(),"rest order");
  same(Object.values(tail).join(),Object.keys(one).filter(k=>k!==key).map(k=>one[k]).join(),"rest slots");
}
const {[sym]:gone, ...strings} = symbols;
same(gone, 42, "excluded symbol");
same(Object.hasOwn(strings,sym), false, "rest without symbol");
same(strings.a, 1, "rest with string");
const numeric = {text:5, 0:"zero", 8:"eight"};
const {0:zero, ...others} = numeric;
same(zero, "zero", "index");
same(Object.values(others).join(),"eight,5","rest numeric order");
const watched = {x:4};
const derived = Object.create(watched);
function inheritedRead() { return derived.y; }
for (let i=0; i<12; i++) same(inheritedRead(), undefined, "absent property");
Object.assign(watched, {y:15});
same(inheritedRead(), 15, "negative lookup invalidation");
class Box {
  #number = 13;
  constructor() { this.left = 1; }
  read() { return this.#number; }
}
const box = new Box();
const seen = new WeakMap();
seen.set(box, "owner");
Object.assign(box, {left:5,right:6});
same(box.read(),13,"private brand");
same(seen.get(box),"owner","identity");
same(Object.keys({...box}).join(),"left,right","public fields");
try {
  Object.assign(Object.prototype, {17:"inherited"});
  same(new Array(18)[17], "inherited", "array prototype protection");
} finally {
  delete Object.prototype[17];
}
print("ok");
