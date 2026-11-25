"use strict";

function expect(actual, expected) {
    if (actual !== expected) throw new Error("expected " + expected + ", got " + actual);
}
function sameSlot(o, value) { o.member = value; }
function differentSlot(o, value) { o.member = value; }

const shared = [
    {member: 0, a: 1},
    {member: 0, b: 2},
    {member: 0, c: 3},
    {member: 0, d: 4},
];
const distinct = [
    {member: 0},
    {a: 1, member: 0},
    {a: 1, b: 2, member: 0},
    {a: 1, b: 2, c: 3, member: 0},
];

for (let shapes = 1; shapes <= 4; shapes++) {
    for (let i = 0; i < 120; i++) {
        const j = i % shapes;
        sameSlot(shared[j], i);
        differentSlot(distinct[j], -i);
        expect(shared[j].member, i);
        expect(distinct[j].member, -i);
    }
}
expect(shared[2].c, 3);
expect(distinct[3].c, 3);

Object.freeze(shared[0]);
let threw = false;
try { sameSlot(shared[0], 0); } catch (error) { threw = error instanceof TypeError; }
expect(threw, true);
expect(shared[0].member, 116);

let receiver;
let written;
const ancestor = {set member(value) { receiver = this; written = value; }};
delete distinct[1].member;
Object.setPrototypeOf(distinct[1], ancestor);
differentSlot(distinct[1], 77);
expect(receiver, distinct[1]);
expect(written, 77);
expect(Object.hasOwn(distinct[1], "member"), false);
Object.defineProperty(distinct[1], "member", {value: 3, writable: true});
differentSlot(distinct[1], 78);
expect(distinct[1].member, 78);
