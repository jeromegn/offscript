"use strict";

function setFlag(o, v) { o.flags = v; }
function readAt(a, k) { return a[k]; }
const addOne = x => x + 1;
function update(items, target, n) {
  for (let i = 0; i < n; ++i) setFlag(target, addOne(readAt(items, i)));
  return target.flags;
}
function lookup(items, k) { return readAt(items, k); }

const target = { flags: 0 };
if (update([1, "mixed", 3], target, 3) !== 4) throw new Error("compact store");

let calls = 0;
const accessor = { get flags() { return 42; }, set flags(v) { ++calls; if (v === 4) throw new Error("setter"); } };
const hole = [, 1];
Object.setPrototypeOf(hole, { get 0() { return 7; } });
if (lookup(hole, 0) !== 7 || lookup([undefined, "x"], 0) !== undefined ||
    lookup([1, 2], 1) !== 2 || lookup({ "-1": 8 }, -1) !== 8) throw new Error("element slow paths");

function checkStack(thunk, message, leaf, caller) {
  try {
    thunk();
  } catch (error) {
    if (error.message.indexOf(message) !== -1 && error.stack.includes(leaf) && error.stack.includes(caller)) return;
    throw error;
  }
  throw new Error("missing exception");
}
checkStack(() => update([3], accessor, 1), "setter", "setFlag", "update");
if (calls !== 1) throw new Error("replayed setter");
const fixed = Object.freeze({ flags: 9 });
checkStack(() => update([1], fixed, 1), "", "setFlag", "update");
if (fixed.flags !== 9) throw new Error("wrote a frozen property");
checkStack(() => lookup(null, 0), "", "readAt", "lookup");

let coercions = 0;
const key = { toString() { ++coercions; return "0"; } };
if (lookup(["value"], key) !== "value" || coercions !== 1) throw new Error("replayed index coercion");


function readSecond(a) { return a[1]; }
function sumSecond(a, n) {
  let sum = 0;
  for (let i = 0; i < n; ++i) sum += readSecond(a);
  return sum;
}
const numbers = new Array(2);
numbers[0] = NaN;
numbers[1] = 1.25;
if (sumSecond(numbers, 4) !== 5 || sumSecond(["boxed", 1.25], 4) !== 5) throw new Error("dense numeric read");
delete numbers[1];
Object.setPrototypeOf(numbers, { get 1() { throw new Error("hole getter"); } });
checkStack(() => sumSecond(numbers, 1), "hole getter", "readSecond", "sumSecond");
