function eq(actual, expected) { if (actual !== expected) throw new Error(actual + ' != ' + expected); }
globalThis.receiverName = 'global';
function read() { return this.receiverName; }
var a = { receiverName: 'A', method: read }, b = { receiverName: 'B', method: read };
var detached = a.method;
eq(detached(), 'global');
var ignored = b.method;
eq(detached(), 'global'); eq(a.method(), 'A'); eq(b.method(), 'B');
var computed = 'method'; detached = a[computed]; eq(detached(), 'global');
var inherited = Object.create(a); detached = inherited.method; eq(detached(), 'global');
var symbol = Symbol('method'); a[symbol] = read;
detached = a[symbol]; eq(detached(), 'global'); eq(a[symbol](), 'A');
detached = Object.getOwnPropertyDescriptor(a, 'method').value; eq(detached(), 'global');

var getter = function () { return this.receiverName; };
var setter = function (value) { this.receiverWritten = value; };
Object.defineProperty(a, 'accessor', { get: getter, set: setter });
eq(a.accessor, 'A'); eq(getter(), 'global');
a.accessor = 7; eq(a.receiverWritten, 7);
setter(8); eq(globalThis.receiverWritten, 8); eq(a.receiverWritten, 7);
var publicGet = Object.getOwnPropertyDescriptor(a, 'accessor').get;
eq(publicGet(), 'global');

// Reading an intentionally captured function must not overwrite its capture.
function makeArrow() { return () => this.receiverName; }
var holder = { receiverName: 'holder', bound: read.bind(a), arrow: makeArrow.call(a) };
var bound = holder.bound, arrow = holder.arrow;
eq(bound(), 'A'); eq(arrow(), 'A');
eq(read.call(b), 'B'); eq(read.apply(a, []), 'A');
print('detached sloppy ok');
