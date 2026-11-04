function check(a, b) { if (!Object.is(a, b)) throw new Error(String(a) + ' != ' + String(b)); }
function f(a,b,c,d,e,g) { return [a,b,c,d,e,g].join(':'); }
function small(a,b) { return a + b; }
function count(a) { return arguments.length + ':' + arguments[4] + ':' + a; }
function calls() {
  check(f(1,2,3,4,5,6), '1:2:3:4:5:6');
  check(f(1,2,3,4,5), '1:2:3:4:5:');
  check(f(1,2), '1:2::::');
  check(small(1,2,3,4,5,6), 3);
  check(count(1,2,3,4,5,6), '6:5:1');
  check(f.apply(null, [1,2,3,4,5,6]), '1:2:3:4:5:6');
}
for (var i = 0; i < 4; i++) calls();
var order = '';
function arg(x) { order += x; return x; }
check(f(arg(1),arg(2),arg(3),arg(4),arg(5),arg(6)), '1:2:3:4:5:6'); check(order, '123456');
var original = f;
f = new Proxy(f, {apply: function (t,r,a) { return a.length + ':' + a[5]; }});
check(f(1,2,3,4,5,6), '6:6'); f = original;
function strict(a,b,c,d,e) { 'use strict'; return this; }
check(strict(1,2,3,4,5), undefined);
var obj = {m:strict}; check(obj.m(1,2,3,4,5), obj);
var arrow = (a,b,c,d,e) => e;
check(arrow(1,2,3,4,5), 5);
function K(a,b,c,d,e,f) { this.x = f; }
check(new K(1,2,3,4,5,6).x, 6);
function thrown(a,b,c,d,e) { throw e; }
try { thrown(1,2,3,4,'yes'); } catch (e) { check(e, 'yes'); }
// Five arguments to the captured prelude invoke: reviver, holder, key,
// value and the ES2025 context. All are evaluated before invoking reviver.
var seen = [];
var parsed = JSON.parse('{"x":1,"a":[2]}', function(k,v,c) { seen.push(k + ':' + (c.source || '')); return v; });
check(parsed.a[0], 2); check(seen.join(','), 'x:1,0:2,a:,:');
check(f(...[1,2,3,4,5,6,7]), '1:2:3:4:5:6');
function tail(n,a,b,c,d,e) { 'use strict'; if (!n) return e; return tail(n-1,a,b,c,d,e); }
check(tail(10000,1,2,3,4,5),5);
function looped(a,b,c,d,e,f) { var s = 0; for (var i = 0; i < a; i++) s += e + f; return s; }
check(looped(10,0,0,0,2,3),50);
check(looped(1,0,0,0,2),NaN);
print('ok');
