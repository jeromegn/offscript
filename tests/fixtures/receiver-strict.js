'use strict';
function eq(actual, expected) { if (actual !== expected) throw new Error('receiver mismatch'); }
function read() { return this; }
var a = { method: read }, b = { method: read };
var detached = a.method;
eq(detached(), undefined);
var ignored = b.method; eq(detached(), undefined); eq(a.method(), a);
var symbol = Symbol('method'); a[symbol] = read;
detached = a[symbol]; eq(detached(), undefined); eq(a[symbol](), a);
Object.defineProperty(a, 'accessor', { get: read });
eq(a.accessor, a); eq(read(), undefined);
class Receiver { constructor() {} method() { return this; } }
var instance = new Receiver(); detached = instance.method;
eq(detached(), undefined); eq(instance.method(), instance);
print('detached strict ok');
