function check(ok) { if (!ok) throw new Error('oxc tagged template'); }
var saved, effects = [];
var receiver = { tag(t, a, b) {
  check(this === receiver);
  check(Object.isFrozen(t) && Object.isFrozen(t.raw));
  if (saved) check(saved === t); else saved = t;
  check(t[0] === '😀\n' && t.raw[0] === '😀\\n');
  return [a, b];
} };
function make(n) {
  var prefix = '😀';
  return function child() { return receiver.tag`😀\n${(effects.push('a'), n)}é${(effects.push('b'), prefix)}tail`; };
}
var cold = make(1), warm = make(2), hot = make(3), later = make(4);
for (var i = 0; i < 4; i++) {
  check(cold()[0] === 1 && warm()[0] === 2 && hot()[0] === 3 && later()[0] === 4);
}
check(effects.join('') === 'abababababababababababababababab');
function invalid() { return (function (t) { return t[0] === undefined && t.raw[0] === '\\unicode'; })`\unicode`; }
function* suspended() {
  return (yield receiver).tag`😀\n${yield 1}é${yield 2}tail`;
}
// A separate source site has a separate template object.
saved = undefined;
for (var i = 0; i < 4; i++) {
  check(invalid());
  var g = suspended();
  check(g.next().value === receiver && g.next(receiver).value === 1);
  check(g.next(7).value === 2);
  check(g.next(8).value.join(',') === '7,8');
}
function tail(t, n) { 'use strict'; if (n === 0) return t[0] === 'next'; return tail`next${n - 1}`; }
check(tail(null, 1500));
print('oxc tagged templates ok');
