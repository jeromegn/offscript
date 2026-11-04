function equal(a, b) { if (!Object.is(a, b)) throw new Error(String(a) + ' != ' + String(b)); }
function read(s) { return s.charCodeAt; }
function call(s, i) { return s.charCodeAt(i); }
var original = Object.getOwnPropertyDescriptor(String.prototype, 'charCodeAt');
var literal = 'abc', flat = ['dé', '中'].join(''), rope = flat;
for (var i = 0; i < 8; i++) rope += rope;
for (var i = 0; i < 4; i++) {
  equal(read(literal), original.value);
  equal(call(flat, 1), 233);
  equal(call(rope, 2), 20013);
}
String.prototype.charCodeAt = function (i) { return this.length + i; };
equal(call(literal, 1), 4);
equal(read(flat), String.prototype.charCodeAt);
var reads = 0, receiver;
Object.defineProperty(String.prototype, 'charCodeAt', { configurable: true, get: function () {
  'use strict'; reads++; receiver = this; return original.value;
}});
equal(call(literal, 1), 98); equal(receiver, literal);
equal(read(flat), original.value); equal(receiver, flat); equal(reads, 2);
delete String.prototype.charCodeAt;
var objectPrototype = Object.getPrototypeOf(String.prototype);
var inherited = Object.create(objectPrototype);
Object.defineProperty(inherited, 'charCodeAt', { configurable: true, get: function () {
  'use strict'; receiver = this; return original.value;
}});
Object.setPrototypeOf(String.prototype, inherited);
equal(call(literal, 2), 99); equal(receiver, literal);
var traps = 0;
Object.setPrototypeOf(String.prototype, new Proxy(inherited, { get: function (o, k, r) {
  traps++; return Reflect.get(o, k, r);
}}));
equal(call(flat, 0), 100); equal(receiver, flat); equal(traps, 1);
Object.setPrototypeOf(String.prototype, objectPrototype);
Object.defineProperty(String.prototype, 'charCodeAt', original);
equal(call(literal, 0), 97);
// Argument evaluation follows the read; its mutation affects the next call.
equal(call(literal, { valueOf: function () { String.prototype.charCodeAt = function () { return -0; }; return 1; }}), 98);
equal(call(literal, 0), -0);
Object.defineProperty(String.prototype, 'charCodeAt', original);
// The same site may also receive an object with an own method.
equal(call({charCodeAt: function () { return NaN; }}, 0), NaN);
equal(call(literal, 0), 97);
print('ok');
