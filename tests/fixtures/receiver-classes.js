"use strict";
function eq(actual, expected) { if (actual !== expected) throw new Error('class receiver mismatch'); }
var reads = 0;
class Base {
    constructor() {}
    method() { return this; }
    get callback() { eq(this.marker, 42); return this.method; }
}
class Derived extends Base {
    #method(value) { eq(this.marker, 42); return value; }
    #read() { return this; }
    target() { reads++; return this; }
    probe() {
        eq(super.method(), this);
        eq(super.callback(), this);
        var detached = super.method;
        eq(detached(), undefined);
        eq(this.target().#method(7), 7);
        eq(reads, 1);
        eq((this.#read)(), this);
        detached = this.#read;
        eq(detached(), undefined);
    }
}
var instance = new Derived(); instance.marker = 42; instance.probe();
print('class receivers ok');
