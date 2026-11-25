"use strict";

function call0(fn, n) {
  for (let i = 0; i < n; ++i) fn();
}
function call1(fn, n) {
  for (let i = 0; i < n; ++i) fn(i);
}
function call2(fn, n) {
  for (let i = 0; i < n; ++i) fn(i, 2);
}
function call3(fn, n) {
  for (let i = 0; i < n; ++i) fn(i, 2, 3);
}
function callOnce(fn, a, b) {
  return fn(a, b);
}

const seen = [];
function record(a = "missing", b = "missing", c = "missing") {
  if (this !== undefined) throw new Error("wrong strict receiver");
  seen.push([a, b, c].join(","));
}
call0(record, 1);
call1(record, 1);
call2(record, 1);
call3(record, 1);
call2(new Proxy(record, {}), 1);
call1(record.bind(undefined, "bound"), 1);
if (seen.join(";") !== "missing,missing,missing;0,missing,missing;0,2,missing;0,2,3;0,2,missing;bound,0,missing") {
  throw new Error(seen.join(";"));
}

function makeArrow() { return (a, b) => this.total += a + b; }
const receiver = { total: 5 };
const arrow = makeArrow.call(receiver);
call2(arrow, 3);
if (callOnce(arrow, 4, 3) !== 21 || receiver.total !== 21) throw new Error("wrong lexical receiver");
