// Method calls with a guarded fast path for one built-in (src/intrinsics.rs):
// the fast path applies only to the original built-in and the operand kinds
// it handles; everything else is the ordinary call.
function check(actual, expected, label) {
  if (actual !== expected && !(actual !== actual && expected !== expected)) {
    throw new Error(label + ': ' + String(actual).slice(0, 80) + ' !== ' + String(expected).slice(0, 80));
  }
  if (actual === 0 && expected === 0 && 1 / actual !== 1 / expected) {
    throw new Error(label + ': the sign of zero differs');
  }
}
function throwsType(f, label) {
  try { f(); } catch (e) { check(e instanceof TypeError, true, label); return; }
  throw new Error(label + ': no TypeError');
}

var flat = ['abc', 'def'].join('');
var literal = 'xyz';
var wide = ['hé', '中llo'].join('');
var rope = flat;
for (var r = 0; r < 8; r++) rope = rope + rope;

function strings(s, i) {
  return [s.charCodeAt(i), s.charAt(i), s.slice(i), s.slice(i, i + 2), s.substring(i), s.substring(i + 2, i),
    s.indexOf('c'), s.startsWith('ab')];
}
for (var round = 0; round < 3; round++) {
  check(strings(flat, 1).join(), '98,b,bcdef,bc,bcdef,bc,2,true', 'flat string');
  check(strings(literal, 1).join(), '121,y,yz,yz,yz,yz,-1,false', 'literal string');
  check(strings(wide, 2).join(), '20013,中,中llo,中l,中llo,中l,-1,false', 'two-byte string');
  check(strings(rope, 3).join(), '100,d,' + rope.substring(3) + ',de,' + rope.substring(3) + ',de,2,true', 'rope');
}

// Index conversions: fractions truncate, -0 and NaN are zero, out of range.
check(flat.charCodeAt(1.9), 98, 'fraction');
check(flat.charCodeAt(-0), 97, 'negative zero');
check(flat.charCodeAt(NaN), 97, 'NaN index');
check(flat.charCodeAt(-1), NaN, 'negative index');
check(flat.charCodeAt(6), NaN, 'past the end');
check(flat.charCodeAt(Infinity), NaN, 'infinite index');
check(flat.charAt(6), '', 'charAt past the end');
check(flat.charCodeAt('2'), 99, 'string index');
check(flat.charCodeAt(undefined), 97, 'undefined index');
var conversions = [];
var index = { valueOf: function () { conversions.push('valueOf'); return 4; } };
check(flat.charCodeAt(index), 101, 'object index');
check(flat.slice(index, { [Symbol.toPrimitive]: function () { conversions.push('prim'); return 5; } }), 'e', 'object positions');
check(conversions.join(), 'valueOf,valueOf,prim', 'conversions ran');
check(flat.slice(-2), 'ef', 'relative slice');
check(flat.slice(2, -1), 'cde', 'relative end');
check(flat.slice(4, 2), '', 'empty slice');
check(flat.slice(-Infinity, Infinity), flat, 'infinite slice');
check(flat.substring(5, -3), 'abcde', 'substring swaps');
check(flat.substring(NaN, 2), 'ab', 'NaN substring');
check(flat.indexOf(''), 0, 'empty search');
check(flat.indexOf({ toString: function () { return 'de'; } }), 3, 'converted search');
check(flat.startsWith(''), true, 'empty prefix');
check(flat.startsWith('abcdefg'), false, 'longer prefix');
throwsType(function () { flat.startsWith(/a/); }, 'RegExp prefix');

// Receivers that are not strings take the ordinary call.
var boxed = new String('boxed');
check(boxed.charCodeAt(0), 98, 'String object');
check(String.prototype.charAt.call(12345, 1), '2', 'Number receiver');
throwsType(function () { String.prototype.charCodeAt.call(undefined, 0); }, 'undefined receiver');

// Arrays.
var a = [1, 2];
check(a.push(3), 3, 'numeric push');
check(a.push('x'), 4, 'push of a string');
check(a.pop(), 'x', 'pop');
check(a.pop(), 3, 'numeric pop');
check(a.length, 2, 'length after pop');
check([].pop(), undefined, 'empty pop');
var holes = [1, , 3];
holes.length = 2;
Array.prototype[1] = 'inherited';
check(holes.pop(), 'inherited', 'pop of a hole reads the prototype');
delete Array.prototype[1];
var frozen = Object.freeze([1]);
throwsType(function () { frozen.push(2); }, 'frozen push');
throwsType(function () { frozen.pop(); }, 'frozen pop');
var fixed = [1, 2];
Object.defineProperty(fixed, 'length', { writable: false });
throwsType(function () { fixed.pop(); }, 'pop with a read-only length');
var arrayLike = { length: 1, push: Array.prototype.push, pop: Array.prototype.pop };
check(arrayLike.push('y'), 2, 'generic push');
check(arrayLike.pop(), 'y', 'generic pop');

// Math.
check(Math.floor(2.5), 2, 'floor');
check(Math.floor(-0.5), -1, 'floor of a negative fraction');
check(Math.floor(-0), -0, 'floor keeps -0');
check(Math.ceil(-0.5), -0, 'ceil to -0');
check(Math.trunc(-2.7), -2, 'trunc');
check(Math.abs(-0), 0, 'abs of -0');
check(Math.abs(-3), 3, 'abs');
check(Math.sqrt(2), 1.4142135623730951, 'sqrt');
check(Math.imul(0x7fffffff, 3), 2147483645, 'imul');
check(Math.imul(-1, 8.9), -8, 'imul truncates');
check(Math.min(0, -0), -0, 'min of zeros');
check(Math.max(-0, 0), 0, 'max of zeros');
check(Math.max(NaN, 1), NaN, 'max with NaN');
check(Math.floor('7.5'), 7, 'floor of a string');
var order = [];
check(Math.max({ valueOf: function () { order.push(1); return 1; } }, { valueOf: function () { order.push(2); return 2; } }), 2, 'max of objects');
check(order.join(), '1,2', 'max converts in order');

// The callee is read before the arguments run, as in any call.
var original = String.prototype.charCodeAt;
check(flat.charCodeAt((String.prototype.charCodeAt = function () { return 'late'; }, 1)), 98, 'callee read first');
check(flat.charCodeAt(1), 'late', 'replaced method');
String.prototype.charCodeAt = original;
check(flat.charCodeAt(1), 98, 'restored method');

// Own properties, accessors, deletions and wrappers are ordinary calls.
var own = [1, 2];
own.push = function (x) { return 'own ' + x; };
check(own.push(3), 'own 3', 'own push');
Object.defineProperty(String.prototype, 'charAt', { get: function () { return function () { return 'getter'; }; }, configurable: true });
check(flat.charAt(0), 'getter', 'accessor');
delete String.prototype.charAt;
throwsType(function () { flat.charAt(0); }, 'deleted method');
String.prototype.charAt = function (i) { return 'replaced ' + i; };
check(flat.charAt(0), 'replaced 0', 'replaced charAt');
var floor = Math.floor;
Math.floor = function (x) { return 'wrapped ' + floor(x); };
check(Math.floor(1.5), 'wrapped 1', 'wrapped Math.floor');
Math.floor = floor.bind(Math);
check(Math.floor(1.5), 1, 'bound Math.floor');
Math.floor = floor;
var calls = 0;
Math.imul = new Proxy(Math.imul, { apply: function (target, self, args) { calls++; return target.apply(self, args); } });
check(Math.imul(3, 4), 12, 'proxied imul');
check(calls, 1, 'proxy trap ran');

// A built-in moved to another receiver still runs on that receiver.
var holder = { charCodeAt: original, toString: function () { return 'qrs'; } };
check(holder.charCodeAt(0), 113, 'built-in on an object receiver');
var mathLike = { floor: floor };
check(mathLike.floor(3.7), 3, 'Math.floor on another receiver');

// `new` is never an intrinsic call.
throwsType(function () { new Math.floor(1); }, 'new of a built-in');
throwsType(function () { new flat.charCodeAt(0); }, 'new of a method');
print('ok');
