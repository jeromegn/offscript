"use strict";

function expect(actual, expected) {
    if (actual !== expected) throw new Error("expected " + expected + ", got " + actual);
}

const proto = {
    marker: 8,
    get length() { return this.offset + 2; },
    method() { return this.offset + 3; },
};
const other = {
    padding: 0,
    get length() { return this.offset + 20; },
    marker: 18,
    get method() { return function () { return this.offset + 30; }; },
};
const a = {__proto__: proto, offset: 5};
const b = {__proto__: other, offset: 6};
const c = {offset: 7, length: 50, marker: 51, method() { return 52; }};
const d = {
    offset: 8,
    get length() { return this.offset + 40; },
    get marker() { return this.offset + 41; },
    get method() { return function () { return this.offset + 42; }; },
};
const missing = {__proto__: null, offset: 0};

function scoreLength(o) { return o.length + 1; }
function marker(o) { return o.marker; }
function method(o) { return o.method(); }
function check(o, length, data, call) {
    expect(scoreLength(o), length);
    expect(marker(o), data);
    expect(method(o), call);
}

for (let i = 0; i < 100; i++) check(a, 8, 8, 8);
for (let i = 0; i < 100; i++) {
    check(a, 8, 8, 8);
    check(b, 27, 18, 36);
    check(c, 51, 51, 52);
    check(d, 49, 49, 50);
    expect(marker(missing), undefined);
    expect(scoreLength([1, 2]), 3);
    expect(scoreLength("abc"), 4);
    expect(scoreLength(new Uint8Array(4)), 5);
}

Object.defineProperty(proto, "length", {value: 100, writable: true});
proto.marker = 9;
proto.method = function () { return this.offset + 4; };
check(a, 101, 9, 9);
check(b, 27, 18, 36);
Object.setPrototypeOf(a, other);
check(a, 26, 18, 35);
delete a.offset;
a.offset = 20;
check(a, 41, 18, 50);

const root = { get length() { return this.offset + 200; } };
const middle = {__proto__: root};
const leaf = {__proto__: middle, offset: 12};
for (let i = 0; i < 50; i++) expect(scoreLength(leaf), 213);
Object.defineProperty(middle, "length", {value: 10, configurable: true});
expect(scoreLength(leaf), 11);
delete middle.length;
expect(scoreLength(leaf), 213);
