function check(a, e, l) { if (a !== e) throw new Error(l + ': ' + a + ' !== ' + e); }
function expectThrow(type, f, l) { try { f(); } catch (e) { check(e instanceof type, true, l + ' type ' + e); return; } throw new Error(l + ': no throw'); }
var outer = 'outer';
function d1(a, b = {}) { return typeof b; }
check(d1(1), 'object', 'object default');
function d2(a, b = []) { b.push(a); return b; }
check(d2(1) !== d2(1), true, 'fresh default per call'); check(d2(2).length, 1, 'array default');
function d3(a, b = a + 1) { return b; }
check(d3(1), 2, 'default reads earlier param');
function d4(a = b, b) { return a; }
expectThrow(ReferenceError, function () { d4(); }, 'TDZ later param');
function d5(a = a) { return a; }
expectThrow(ReferenceError, function () { d5(); }, 'TDZ self');
function d6(a = outer) { var outer = 'body'; return a; }
check(d6(), 'outer', 'body var does not shadow default');
function d7(a = outer.length) { var outer = 'longer body'; return a; }
check(d7(), 5, 'body var in default expression');
function d8(a = outer + '!') { let outer = 'x'; return a; }
check(d8(), 'outer!', 'body lexical in default expression');
function d9(a = () => b, b = 2) { return a(); }
check(d9(), 2, 'closure default');
function d10(a = arguments.length) { return a; }
check(d10(undefined, 1, 2), 3, 'arguments in default');
var side = 0;
function d11(a = ++side, b = { n: a }) { return b.n; }
check(d11(), 1, 'effects in order'); check(d11(5), 5, 'given value skips default'); check(side, 1, 'default evaluated only when undefined');
function d12(a = [1, 2].map(function (x) { return x * 2; })) { return a.join(); }
check(d12(), '2,4', 'function expression in default');
function d13(a, b = a.x) { return b; }
check(d13({ x: 7 }), 7, 'member of earlier param');
expectThrow(TypeError, function () { d13(); }, 'default throws');
function d14(a = this) { return a; }
check(d14.call(5) instanceof Number, true, 'this in default');
function d15(a = {}, ...rest) { return Object.keys(a).length + rest.length; }
check(d15(undefined, 1, 2), 2, 'default and rest');
function d16(a = new.target) { return a; }
check(d16(), undefined, 'new.target in default'); check(new d16() !== undefined, true, 'new.target with new');
function d17(a = typeof f17) { function f17() {} return a; }
check(d17(), 'undefined', 'body function not visible to default');
check(d1.length, 1, 'length counts params before the first default');
print('defaults ok');
