const out = console.log;
function chars(s) { return s.charCodeAt(1) + ':' + s.charAt(1) + ':' + s.slice(1); }
for (let i = 0; i < 10; i++) chars('abc');
out(chars('abc'));
const old = Object.getOwnPropertyDescriptor(String.prototype, 'charAt');
let receiver;
Object.defineProperty(String.prototype, 'charAt', {configurable: true, get() {
  'use strict'; receiver = this; return function () { return 'getter'; };
}});
out(chars('abc'), typeof receiver, String(receiver));
Object.defineProperty(String.prototype, 'charAt', old);
out(chars('abc'));
const r = /a/g;
out(r.test('aba'), r.lastIndex, r.test('aba'), r.lastIndex);
const oldExec = RegExp.prototype.exec;
RegExp.prototype.exec = function () { return null; };
out(r.test('aba'));
RegExp.prototype.exec = oldExec;
r.lastIndex = 0;
out(r.test('aba'), r.lastIndex);
Object.freeze(r);
try { r.test('aba'); } catch (e) { out(e.name); }
out(Object.isFrozen(r), r.lastIndex);
const proto = Object.create(null);
Object.defineProperty(proto, 'name', {value: 'hidden', configurable: true});
proto.x = 10;
Object.seal(proto);
out(Object.keys(proto).join(','), Object.getOwnPropertyNames(proto).join(','), Object.isSealed(proto));
