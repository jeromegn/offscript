// RegExp.prototype.test calls RegExpExec: the built-in exec unless the
// receiver or %RegExp.prototype% supplies another, observed on every call.
function show(label, value) { console.log(label + ': ' + JSON.stringify(value)); }
var re = /^[a-z]+$/;
show('plain', [re.test('abc'), re.test('ab1'), re.test('')]);
var g = /a/g;
show('global lastIndex', [g.test('aa'), g.lastIndex, g.test('aa'), g.lastIndex, g.test('aa'), g.lastIndex]);
var y = /[a-z]+/y; y.lastIndex = 3;
show('sticky', [y.test('abc def'), y.lastIndex, y.test('abc def'), y.lastIndex]);
// A flag getter replaced: test reads the internal flags, not the getter.
var globalDesc = Object.getOwnPropertyDescriptor(RegExp.prototype, 'global');
Object.defineProperty(RegExp.prototype, 'global', { get: function () { return true; }, configurable: true });
var notGlobal = /a/;
show('flag getter ignored by test', [notGlobal.test('a'), notGlobal.lastIndex, notGlobal.test('a')]);
Object.defineProperty(RegExp.prototype, 'global', globalDesc);
// An own exec on one RegExp.
var own = /x/; own.exec = function (s) { return s === 'yes' ? [] : null; };
show('own exec', [own.test('yes'), own.test('x'), /x/.test('x')]);
// A subclass overriding exec.
class Sub extends RegExp { exec(s) { this.calls = (this.calls || 0) + 1; return super.exec(s); } }
var sub = new Sub('b');
show('subclass', [sub.test('abc'), sub.test('xyz'), sub.calls]);
// Replacing and restoring %RegExp.prototype%.exec.
var exec = RegExp.prototype.exec, seen = [];
RegExp.prototype.exec = function (s) { seen.push(s); return exec.call(this, s); };
show('patched exec', [re.test('abc'), /\d/.test('x1'), seen]);
RegExp.prototype.exec = function () { return null; };
show('exec returning null', [re.test('abc')]);
RegExp.prototype.exec = function () { return 5; };
try { re.test('abc'); show('non-object result', 'no error'); } catch (e) { show('non-object result', e.constructor.name); }
RegExp.prototype.exec = exec;
show('restored', [re.test('abc'), re.test('1')]);
delete RegExp.prototype.exec;
try { re.test('abc'); show('deleted exec', 'no error'); } catch (e) { show('deleted exec', e.constructor.name); }
RegExp.prototype.exec = exec;
show('re-added', [re.test('abc')]);
