function same(a, b) { if (!Object.is(a, b)) throw new Error(String(a) + ' != ' + String(b)); }
function twice(x) { return x * 2; }
function use(x) { return twice(x) + 1; }
for (var i = 0; i < 20; i++) same(use(i), i * 2 + 1);
same(use(-0), 1); same(use(NaN), NaN); same(use(Infinity), Infinity);
var saved = twice;
twice = function (x) { return 'a'; };
same(use(1), 'a1');
twice = new Proxy(saved, {apply: function (f, t, a) { return Reflect.apply(f, t, a) + 3; }});
same(use(2), 8);
twice = saved;
same(use(3), 7);
function mixed(x) { if (x) return x * 3; return undefined; }
function mixedUse(x) { return mixed(x) + 1; }
same(mixedUse(0), NaN); same(mixedUse(2), 7);
function generic(x) { return mixed(x); }
same(generic(0), undefined); same(generic(3), 9);
function zero(x) { return x * 0; }
function sign(x) { return 1 / zero(x); }
same(sign(-1), -Infinity); same(sign(1), Infinity);
function final(x) { try { return x * 2; } finally { use(99); } }
same(final(3) + 1, 7);
function fail(x) { if (x === 2) throw 'expected'; return x * 2; }
function caught(x) { try { return fail(x) + 1; } catch (e) { return e; } }
same(caught(1), 3); same(caught(2), 'expected'); same(caught(3), 7);
function recursion(x) { if (!x) return -0; return recursion(x - 1) * 2; }
same(1 / recursion(5), -Infinity);
print('ok');
