// Generic JSArgs entries must retain each Function's distinct code identity.
function check(ok) { if (!ok) throw new Error('shared adapter'); }
function zero() { return 10; }
function first(a) { return a; }
function third(a, b, c) { return c; }
function sixth(a, b, c, d, e, f) { return f; }
function another(a) { return a + 100; }
const fs = [zero, first, third, sixth, another];
for (let i = 0; i < 100; i++) {
  check(Reflect.apply(fs[0], null, [1, 2, 3, 4, 5, 6, 7]) === 10);
  check(fs[1].apply(null, [i, 2, 3, 4, 5, 6, 7]) === i);
  check(fs[2].apply(null, [1, 2, i, 4, 5, 6, 7]) === i);
  check(fs[3].apply(null, [1, 2, 3, 4, 5, i, 7]) === i);
  check(fs[4].apply(null, [i]) === i + 100);
  check(fs[2].apply(null, []) === undefined);
  check(fs[3].apply(null, []) === undefined);
}
let calls = 0;
const argumentsLike = { length: 7, get 0() { calls++; first(999); return 42; } };
check(first.apply(null, argumentsLike) === 42 && calls === 1);
function make(n) { return function(a) { return n + a; }; }
const a = make(1), b = make(2);
check(a.apply(null, [4, 0, 0, 0, 0, 0, 0]) === 5);
check(b.apply(null, [4, 0, 0, 0, 0, 0, 0]) === 6);
function K(a) { this.value = a; }
check(Reflect.construct(K, [23, 2, 3, 4, 5, 6, 7]).value === 23);
function fail(a) { if (a) throw a; return 'ok'; }
try { fail.apply(null, [a, 2, 3, 4, 5, 6, 7]); } catch (e) { check(e === a); }
check(fail.apply(null, []) === 'ok');
check(first.name === 'first' && first.length === 1);
check(first !== another && first.toString().includes('return a'));
print('shared adapters ok');
