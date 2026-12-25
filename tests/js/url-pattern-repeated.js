// A repeated match must return the same captures as the first one.
// Targets the regexp-fold memo: URLPattern's private records say groups:0.
function check(label, actual, expected) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}
const one = new URLPattern({ pathname: '/users/:id' });
for (let i = 0; i < 4; i++) {
  check('exec ' + i, one.exec({ pathname: '/users/42' }).pathname.groups.id, '42');
}
// test() fills the memo, exec() is the first to read captures.
const after = new URLPattern({ pathname: '/items/:id' });
check('test', after.test({ pathname: '/items/7' }), true);
check('test then exec', after.exec({ pathname: '/items/7' }).pathname.groups.id, '7');
// Alternating inputs, misses, and a pattern compile that overwrites the
// engine's input area between the two matches.
for (let i = 0; i < 4; i++) {
  new RegExp('fill' + 'x'.repeat(i * 7) + '(a)(b)');
  const id = i & 1 ? '1001' : '3';
  check('miss ' + i, one.exec({ pathname: '/other/' + id }), null);
  check('alternate ' + i, one.exec({ pathname: '/users/' + id }).pathname.groups.id, id);
  check('alternate again ' + i, one.exec({ pathname: '/users/' + id }).pathname.groups.id, id);
}
// Two groups, an absent optional group, and more groups than the memo keeps.
const two = new URLPattern({ pathname: '/:a/:b' });
const optional = new URLPattern({ pathname: '/foo/:bar?' });
const many = new URLPattern({ pathname: '/:a/:b/:c/:d/:e' });
for (let i = 0; i < 3; i++) {
  const t = two.exec({ pathname: '/left/right' }).pathname.groups;
  check('two ' + i, t.a + '|' + t.b, 'left|right');
  check('optional absent ' + i, optional.exec({ pathname: '/foo' }).pathname.groups.bar, undefined);
  check('optional present ' + i, optional.exec({ pathname: '/foo/x' }).pathname.groups.bar, 'x');
  const m = many.exec({ pathname: '/1/22/333/4444/55555' }).pathname.groups;
  check('many ' + i, [m.a, m.b, m.c, m.d, m.e].join(), '1,22,333,4444,55555');
}
console.log('ok');
