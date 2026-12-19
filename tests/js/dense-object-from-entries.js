"use strict";

function same(actual, expected, label) {
  if (!Object.is(actual, expected)) throw new Error(label + " expected " + expected + " got " + actual);
}
const nested = {};
const mark = Symbol("s");
const keys = {a:1,b:nested, 3:4, 2:5, "":"empty"};
for (let i=0; i<16; i++) {
  keys.a = i;
  const pairs = Object.entries(keys);
  const copy = Object.fromEntries(pairs);
  same(Object.keys(copy).join(), "2,3,a,b,", "enumeration");
  same(copy.a, i, "value");
  same(copy.b, nested, "identity");
  same(copy[""], "empty", "empty key");
  pairs[2][1] = -1;
  same(copy.a, i, "independent storage");
  const result = Object.fromEntries([["a",1],["b",undefined],["a",2],["__proto__",nested],[mark,3],[4,"index"]]);
  same(result.a, 2, "duplicate");
  same(result.b, undefined, "undefined");
  same(Object.hasOwn(result,"b"), true, "undefined present");
  same(Object.getPrototypeOf(result), Object.prototype, "ordinary prototype");
  same(result.__proto__, nested, "data property");
  same(result[mark], 3, "symbol");
  same(result[4], "index", "numeric conversion");
}
const varying = [["p",1],["q",2],["r",3],["s",4]];
for (let i=0; i<6; i++) {
  const actual = Object.fromEntries(varying);
  same(Object.keys(actual).join(), "p,q,r,s", "warm entry layout");
  actual.s = 17;
}
varying[2][0] = "new";
varying[3][1] = nested;
const replaced = Object.fromEntries(varying);
same(Object.keys(replaced).join(),"p,q,new,s","late layout miss");
same(replaced.s,nested,"live pair value");
varying[2][0] = "q";
same(Object.fromEntries(varying).q,3,"late duplicate");
const indexed = [{0:"aa", 1:3}, {1:4, 0:"bb"}, [0,7], [1, -0], [-0, 12]];
for (let i = 0; i < 4; i++) {
  const direct = Object.fromEntries(indexed);
  same(direct.aa, 3, "indexed object key");
  same(direct.bb, 4, "indexed object order");
  same(direct[0], 12, "duplicate numeric key");
  same(direct[1], -0, "numeric pair value");
  same(Object.keys(direct).join(), "0,1,aa,bb", "numeric key order");
}
const exceptional = Object.fromEntries([[NaN, -0], [1.5, 13], [Infinity, 3], [-Infinity, 11]]);
same(exceptional.NaN, -0, "NaN key");
same(exceptional[1.5], 13, "fractional key");
same(exceptional[Infinity], 3, "positive infinity");
same(exceptional[-Infinity], 11, "negative infinity");
let seen = "";
const pairProxy = new Proxy({0:"p", 1:14}, {
  get(t,k) { seen += k; return t[k]; }
});
same(Object.fromEntries([["q",2], pairProxy]).p, 14, "proxy pair");
same(seen, "01", "proxy key then value");
const iter = [["a",1],["b",2],["c",3]].values();
iter.next();
same(Object.keys(Object.fromEntries(iter)).join(), "b,c", "partly consumed");
same(iter.next().done, true, "done");
same(Object.fromEntries(["x","y"].entries())[1], "y", "entries kind");
let log = "";
const obj = {toString() { log += "k"; return "dynamic"; }};
const pair = {get 0(){log+="a";return obj;}, get 1(){log+="b"; return 4;}};
const custom = Object.fromEntries([["a",1], pair, ["later",5]]);
same(log, "abk", "entry before conversion");
same(custom.dynamic, 4, "computed key");
const inherited = ["v",,];
const parent = Object.create(Array.prototype);
Object.defineProperty(parent,"1",{get(){log += "i"; return 9;}});
Object.setPrototypeOf(inherited,parent);
same(Object.fromEntries([["a",1],inherited]).v, 9, "pair hole");
same(log, "abki", "inherited accessor");
const mutable = [["a",1], ["x",2], ["b",3]];
Object.defineProperty(mutable[1],"1",{get(){mutable[2][1]=8;mutable.push(["c",9]);return 4;}});
const changing = Object.fromEntries(mutable);
same(Object.values(changing).join(), "1,4,8,9", "iterator length and mutation");
let closed = 0;
const failing = [["first",1],[{toString(){throw 42;}},2],["last",3]].values();
failing.return = () => {closed++;return {};};
let error;
try { Object.fromEntries(failing); } catch (e) { error = e; }
same(error, 42, "key error");
same(closed, 1, "iterator close");
same(failing.next().value[0], "last", "iterator progress");
const invalid = [["a",1],null].values();
invalid.return = () => {closed++;return {};};
try { Object.fromEntries(invalid); } catch (e) { error = e; }
same(error instanceof TypeError, true, "primitive entry");
same(closed, 2, "invalid close");
const substitute = [["other",17],["x",2]];
const redirect = { [Symbol.iterator]() { return substitute.values(); } };
same(Object.fromEntries(redirect).other,17,"iterated array");
const customNext = [["a",1]].values();
let calls = 0;
customNext.next = () => (++calls === 1 ? {value:["override",8],done:false} : {done:true});
same(Object.fromEntries(customNext).override, 8, "custom next");
same(calls, 2, "next count");
const direct = [["ordinary",1]];
direct[Symbol.iterator] = () => substitute.values();
same(Object.fromEntries(direct).other,17,"own iterator");
const iteratorPrototype = Object.getPrototypeOf([].values());
let closes = 0;
let following;
iteratorPrototype.return = function() {
  closes++;
  following = this.next().value;
  return {};
};
try {
  try { Object.fromEntries([["processed",1],null,["following",2]]); } catch (e) { error = e; }
  same(error instanceof TypeError, true, "malformed array element");
  same(closes, 1, "close after plain prefix");
  same(following[0], "following", "iterator position on close");
} finally {
  delete iteratorPrototype.return;
}
const original = iteratorPrototype.next;
let nextCalls = 0;
iteratorPrototype.next = function() {
  nextCalls++;
  return nextCalls === 1 ? {value:["changed",77],done:false} : {done:true};
};
try {
  const altered = Object.fromEntries([["expected",1]]);
  same(altered.changed,77,"replacement array iterator next");
  same(nextCalls,2,"iterated via override");
} finally {
  iteratorPrototype.next = original;
}
print("ok");
