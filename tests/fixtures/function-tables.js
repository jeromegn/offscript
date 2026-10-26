var checks = 0;
function eq(actual, expected) {
    checks++;
    if (actual !== expected) throw new Error('dispatch check ' + checks + ': ' + actual + ' != ' + expected);
}
function make(base) { return function (offset) { return base + offset; }; }
// These closures share code, but retain distinct environments and identities.
var a = make(10), b = make(20), alias = a;
eq(a === b, false); eq(a === alias, true);
eq(a(1), 11); eq(b(1), 21); eq(alias(2), 12);
// A normal JS property named func cannot expose or overwrite the code slot.
a.func = 0; b.func = a;
eq(a.func, 0); eq(b.func, a); eq(a(3), 13); eq(b(3), 23);
var selected = a;
function swap() { selected = b; return 2; }
eq(selected(swap()), 12); eq(selected(2), 22);
var functions = [];
for (var i = 0; i < 64; i++) functions.push(make(i));
for (i = 0; i < functions.length; i++) eq(functions[i](3), i + 3);

function withThis(x) { return this.base + x; }
var first = { base: 5, method: withThis }, second = { base: 30, method: withThis };
eq(first.method(2), 7); eq(second.method(2), 32); eq(first.method(3), 8);
eq(withThis.call({ base: 6 }, 4), 10);
eq(withThis.apply({ base: 7 }, [5]), 12);
var bound = withThis.bind({ base: 40 });
eq(bound(2), 42); eq(bound === withThis, false);
var getterBox = { seed: 7 };
Object.defineProperty(getterBox, 'method', { get: function () { return make(this.seed); } });
eq(getterBox.method(3), 10);

function Widget(value) { this.value = value; }
Widget.prototype.read = function () { return this.value; };
var instance = new Widget(12);
eq(instance.read(), 12); eq(Object.getPrototypeOf(instance), Widget.prototype);
function factorial(n) { if (n <= 1) return 1; return n * factorial(n - 1); }
eq(factorial(6), 720);
function fail() { throw new Error('dispatch exception'); }
var caught = false;
try { fail(); } catch (error) { caught = true; eq(error.message, 'dispatch exception'); }
eq(caught, true);
eq(Math.sqrt(9), 3);
var pushed = [];
eq(Array.prototype.push.call(pushed, 8), 1); eq(pushed[0], 8);

function* sequence(seed) { yield seed; yield seed + 1; }
var left = sequence(10), right = sequence(40);
eq(left.next().value, 10); eq(right.next().value, 40);
eq(left.next().value, 11); eq(right.next().value, 41);
eq(left.next().done, true); eq(right.next().done, true);
print('function tables ok');
