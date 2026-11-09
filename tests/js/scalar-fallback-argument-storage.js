function eq(actual, expected) {
  if (!Object.is(actual, expected)) throw new Error(String(actual) + ' != ' + String(expected));
}
// Returning arguments rejects the scalar-body specialization. Each call
// needs independent storage even when old argument objects remain reachable.
function capture(a, b, c, d, e) { return arguments; }
var object = { value: 7 };
var calls = [capture(), capture(11), capture('two', object),
             capture(null, false, -0), capture(undefined, NaN, Infinity, object),
             capture(1, 2, 3, 4, 5, 6)];
for (var i = 0; i < calls.length; i++) eq(calls[i].length, i === 5 ? 6 : i);
eq(calls[0][0], undefined);
eq(calls[1][0], 11);
eq(calls[1][1], undefined);
eq(calls[2][0], 'two'); eq(calls[2][1], object);
eq(calls[3][0], null); eq(calls[3][1], false); eq(calls[3][2], -0);
eq(calls[4][0], undefined); eq(calls[4][1], NaN);
eq(calls[4][2], Infinity); eq(calls[4][3], object);
eq(calls[5][5], 6);
var emptyA = capture(), emptyB = capture();
emptyA[0] = object;
eq(emptyA[0], object); eq(emptyB[0], undefined); eq(emptyB.length, 0);
Object.defineProperty(emptyB, '0', { value: 12, writable: true, configurable: true });
eq(emptyA[0], object); eq(emptyB[0], 12);
delete emptyA[0]; eq(emptyB[0], 12);
calls[1][0] = 99;
eq(capture(11)[0], 11);
eq(calls[2][0], 'two');
delete calls[2][0]; eq(calls[2][0], undefined);
eq(capture('two', object)[0], 'two');
object.value = 8; eq(calls[2][1].value, 8);
// Sloppy mapped parameters must still alias their own argument storage.
function mapped(a, b, c, d, e) {
  arguments[0] = 42; eq(a, 42); a = 51; eq(arguments[0], 51);
  return arguments;
}
eq(mapped(1)[0], 51); eq(mapped(2, 3, 4, 5)[3], 5);
function strict(a, b, c, d, e) {
  'use strict'; arguments[0] = 42; eq(a, 1); return arguments;
}
eq(strict(1, 2, 3)[0], 42);
var order = '';
function mark(x) { order += x; return x; }
var nested = capture(mark('a'), capture(mark('b'), mark('c')), mark('d'));
eq(order, 'abcd'); eq(nested[1][0], 'b'); eq(nested[2], 'd');
function fail(a, b, c, d, e) { if (arguments.length) throw arguments; return arguments; }
try { fail(1, object, 3, 4); throw new Error('missing throw'); }
catch (error) { eq(error.length, 4); eq(error[1], object); }
eq(fail().length, 0);
function C(a, b, c, d, e) { this.args = arguments; }
var first = new C(1, object), second = new C(2, object);
eq(first.args[0], 1); eq(second.args[0], 2); eq(first.args[1], object);
print('scalar fallback storage ok');
