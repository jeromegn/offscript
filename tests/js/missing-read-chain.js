// Reads of names an object's chain lacks are undefined until the chain
// changes; every kind of change below must be seen by the same read site.
function show(label, value) { console.log(label + ': ' + JSON.stringify(value)); }
function A() { this.a = 1; }
function B() { this.a = 1; } B.prototype = Object.create(A.prototype);
var b = new B(), lit = { type: 'X', start: 1 };
function readNope(o) { return o.nope; }
function readBoth() { return [readNope(b), readNope(lit)]; }
var log = [];
for (var i = 0; i < 3; i++) log.push(readBoth());
show('missing', log);
A.prototype.nope = 'on A.prototype';
show('added to a prototype', readBoth());
delete A.prototype.nope;
show('deleted again', readBoth());
Object.prototype.nope = 'on Object.prototype';
show('added to Object.prototype', readBoth());
delete Object.prototype.nope;
show('deleted from Object.prototype', readBoth());
var calls = 0;
Object.defineProperty(B.prototype, 'nope', { configurable: true, get: function () { calls++; return 'getter ' + (this === b); } });
show('getter', [readBoth(), calls]);
delete B.prototype.nope;
show('getter removed', readBoth());
Object.setPrototypeOf(B.prototype, { nope: 'new parent' });
show('prototype replaced', readBoth());
Object.setPrototypeOf(lit, null);
show('literal without prototype', readBoth());
Object.setPrototypeOf(lit, Object.prototype);
var proxied = Object.create(new Proxy({}, { get: function (t, k) { return 'trap ' + String(k); } }));
show('proxy on chain', [readNope(proxied), readNope(proxied)]);
b.nope = 'own';
show('own property', readBoth());
