"use strict";

function check(actual, expected, what) {
  if (!Object.is(actual, expected)) throw new Error(what + " expected " + expected + " got " + actual);
}
function verify(obj, keys, values) {
  const list = Object.keys(obj);
  const data = Object.values(obj);
  const pairs = Object.entries(obj);
  check(list.join("|"), keys.join("|"), "key order");
  check(data.length, values.length, "values length");
  check(pairs.length, keys.length, "entries length");
  for (let i = 0; i < list.length; i++) {
    check(data[i], values[i], "value");
    check(pairs[i][0], keys[i], "entry name");
    check(pairs[i][1], values[i], "entry value");
    check(pairs[i].length, 2, "pair size");
    check(pairs[i][2], undefined, "pair hole");
    check(pairs[i].push(i), 3, "grow pair");
    check(pairs[i].pop(), i, "pop pair");
    check(Object.getPrototypeOf(pairs[i]), Array.prototype, "entry realm");
    pairs[i][0] = "mutated";
    pairs[i][1] = 0;
    list[i] = "mutated";
    data[i] = 0;
  }
  const again = Object.entries(obj);
  for (let i = 0; i < keys.length; i++) {
    check(again[i] !== pairs[i], true, "independent pairs");
    check(again[i][0], keys[i], "fresh name");
    check(again[i][1], values[i], "fresh value");
  }
}

const mark = Symbol("mark"), nested = {};
const mixed = {letter:"first", 8:"eight", 2:"two", 0:"zero", "01":nested, "":undefined, [mark]:1, tail:NaN};
const names = ["0","2","8","letter","01","","tail"];
for (let i = 0; i < 5; i++) {
  mixed[8] = i;
  verify(mixed, names, ["zero","two",i,"first",nested,undefined,NaN]);
}
verify({"4294967295":"max", "4294967294":"index", "3.0":"string", "4":"four", "-0":-0},
       ["4","4294967294","4294967295","3.0","-0"], ["four","index","max","string",-0]);
verify({2:undefined, "3d":null, [mark]:false}, ["2","3d"], [undefined,null]);
for (let i = 0; i < 6; i++) {
  verify({only:nested}, ["only"], [nested]);
  verify({a:1,b:2}, ["a","b"], [1,2]);
  verify({b:1,a:2}, ["b","a"], [1,2]);
  verify({a:1,0:2}, ["0","a"], [2,1]);
  verify({[mark]:1}, [], []);
  verify({"":nested}, [""], [nested]);
  verify({0:"first"}, ["0"], ["first"]);
  verify({43:1}, ["43"], [1]);
  verify({"004":3}, ["004"], [3]);
}
verify({}, [], []);
verify("ab", ["0","1"], ["a","b"]);
verify([1,,3], ["0","2"], [1,3]);
const frozen = Object.freeze({foo:nested,3:4});
verify(frozen, ["3","foo"], [4,nested]);
const proto = {inherited:true};
const child = Object.create(proto);
child.x = 7;
Object.defineProperty(child, "hidden", {value:1});
verify(child, ["x"], [7]);
for (const read of [Object.values, Object.entries]) {
  let gets=0;
  const mutable = {
    get first() {
      gets++;
      delete this.remove;
      Object.defineProperty(this, "hidden", {value:42, enumerable:true});
      this.later = 9;
      return "value";
    },
    remove:2
  };
  Object.defineProperty(mutable, "hidden", {value:0, configurable:true});
  const result = read(mutable);
  check(gets, 1, "getter count");
  check(result.length, 2, "snapshot");
  if (read === Object.values) check(result.join("/"), "value/42", "value mutation");
  else check(result.map(pair => pair.join("=")).join("/"), "first=value/hidden=42", "entry mutation");
}
let events = "";
const proxy = new Proxy({a:"A",b:"B"}, {
  ownKeys() {events+="k";return ["b","a"];},
  getOwnPropertyDescriptor(target,k) {events+="d"+k;return Object.getOwnPropertyDescriptor(target,k);},
  get(target,k) {events+="g"+k;return target[k];}
});
check(Object.entries(proxy).map(p => p.join("=")).join("|"), "b=B|a=A", "proxy order");
check(events,"kdbgbdaga","proxy traps");
print("ok");
