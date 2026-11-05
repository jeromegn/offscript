// Native factories create interpreted arrows. Tier-up must preserve the bound
// receiver, lexical arguments and the shared capture cells for old closures.
function factory(x) {
    var n = 0;
    var read = (y) => this.base + arguments[0] + x + y + n;
    return {read: read, bump: function () { x++; n++; }};
}
var f = factory.call({base: 10}, 3);
print(f.read(2));
f.bump();
print(f.read.call({base: 100}, 2));
f.bump();
print(f.read(2));
var concise = (x) => x * 2;
print([concise(4), concise(5), concise(6), concise.length, concise.name].join(" "));
var block = (x) => { var y = x + 1; return y * 3; };
print([block(1), block(2), block(3)].join(" "));
var sameEnd = (x) => (y) => x + y;
print(sameEnd(20)(3));
try { new concise(); } catch (e) { print(e instanceof TypeError); }
print(Object.prototype.hasOwnProperty.call(concise, 'prototype'));
function strictFactory() {
    'use strict';
    var recurse = (n, total) => { if (n === 0) return this.base + total; return recurse(n - 1, total + 1); };
    return recurse;
}
print(strictFactory.call({base: 40})(64, 0));
print('tier0 arrows ok');
