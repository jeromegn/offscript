"use strict";

function expect(actual, expected) {
    if (actual !== expected) throw new Error("expected " + expected + ", got " + actual);
}

let setters = 0;
const proto = {set a(value) { setters++; }, inherited: 9};
function make(a, b, c, d, e) { return {__proto__: proto, a, b, c, d, e}; }
function duplicate(value, key) {
    return {
        __proto__: proto,
        a: 0,
        get a() { throw new Error("overwritten getter"); },
        a: value,
        [key]: 3,
        get b() { return this.a + 2; },
        c: 4,
    };
}
function accessor(value) { return {a: 1, get a() { return value; }}; }

for (let i = 0; i < 100; i++) {
    const object = make(i, 2, 3, 4, 5);
    expect(Object.keys(object).join(","), "a,b,c,d,e");
    expect(object.a + object.e, i + 5);
    expect(object.inherited, 9);

    const computed = duplicate(i, "__proto__");
    expect(Object.getPrototypeOf(computed), proto);
    expect(Object.hasOwn(computed, "__proto__"), true);
    expect(computed.__proto__, 3);
    expect(Object.keys(computed).join(","), "a,__proto__,b,c");
    expect(computed.a, i);
    expect(computed.b, i + 2);
    const overwritten = duplicate(i, "a");
    expect(overwritten.a, 3);
    expect(overwritten.b, 5);
    expect(accessor(i).a, i);
}
expect(setters, 0);
