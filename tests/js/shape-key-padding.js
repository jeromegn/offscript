function check(actual, expected) {
  if (actual !== expected) throw new Error('shape padding: ' + actual + ' != ' + expected);
}

// Fork after an even-sized prefix: the branch's fifth key and its sixth key
// share a physically padded backing. Other branches must retain their keys.
function original(n) { return {a: n, b: 2, c: 3, d: 4, first: 5, tail: 6}; }
function branch(n) { return {a: n, b: 2, c: 3, d: 4, other: 7, end: 8}; }
function sibling(n) { return {a: n, b: 2, c: 3, d: 4, other: 9, last: 10}; }
const held = [];
for (let i = 0; i < 100; i++) {
  held.push(original(i), branch(i), sibling(i));
}
for (let i = 0; i < 100; i++) {
  const x = held[i * 3], y = held[i * 3 + 1], z = held[i * 3 + 2];
  check(Object.keys(x).join(','), 'a,b,c,d,first,tail');
  check(Object.keys(y).join(','), 'a,b,c,d,other,end');
  check(Object.keys(z).join(','), 'a,b,c,d,other,last');
  check(x.a, i);
  check(x.first, 5);
  check(x.other, undefined);
  check(y.end, 8);
  check(y.last, undefined);
  check(z.other, 9);
  check(z.last, 10);
}

// Attribute arrays can share the same bounded prefix policy. Reconfigure a
// branch, append again, delete and enumerate without affecting its siblings.
const left = branch(1), right = branch(2);
Object.defineProperty(left, 'other', {value: 11, writable: false, enumerable: false});
left.extra = 12;
right.extra = 13;
check(Object.getOwnPropertyDescriptor(left, 'other').writable, false);
check(Object.getOwnPropertyDescriptor(right, 'other').writable, true);
check(left.other, 11);
check(right.other, 7);
check(Object.keys(left).join(','), 'a,b,c,d,end,extra');
check(Object.keys(right).join(','), 'a,b,c,d,other,end,extra');
delete left.end;
left.end = 14;
check(Object.keys(left).join(','), 'a,b,c,d,extra,end');
check(right.end, 8);
Object.freeze(left);
check(Object.isFrozen(left), true);
check(Object.isFrozen(right), false);
console.log('shape key padding ok');
