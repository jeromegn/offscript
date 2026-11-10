// Object.keys and for-in share per-shape name lists: results must stay fresh
// arrays, follow shape changes, attributes, index keys, deletions during
// iteration, enumerable prototype properties, and stay correct after the
// cache's budget is spent.
var out = [];
function forIn(o) { var ks = []; for (var k in o) ks.push(k); return ks.join('/'); }

var a = { id: 1, type: 'x', w: 2 };
var b = { id: 3, type: 'y', w: 4 };            // same shape as a
var k1 = Object.keys(a), k2 = Object.keys(b);
k1.push('mutated'); k1[0] = 'changed';
out.push(k1.join('/'), k2.join('/'), Object.keys(a).join('/'), k1 === k2);
a.extra = 5;
out.push(Object.keys(a).join('/'), Object.keys(b).join('/'), forIn(a), forIn(b));
delete a.type;
out.push(Object.keys(a).join('/'), forIn(a));

// Non-enumerable and accessor properties, frozen objects.
var c = { p: 1, q: 2 };
Object.defineProperty(c, 'hidden', { value: 3, enumerable: false });
Object.defineProperty(c, 'acc', { get: function () { return 4; }, enumerable: true, configurable: true });
out.push(Object.keys(c).join('/'), forIn(c));
var f = Object.freeze({ m: 1, n: 2 });
out.push(Object.keys(f).join('/'), forIn(f));

// Index-like keys first, ascending.
var idx = { b: 1, 10: 'ten', a: 2, 2: 'two' };
out.push(Object.keys(idx).join('/'), forIn(idx));

// Enumerable properties on the prototype chain, shadowing, and later
// additions to the prototype.
var proto = { inherited: 1, shadowed: 2 };
var child = Object.create(proto);
child.own = 3; child.shadowed = 4;
out.push(forIn(child), Object.keys(child).join('/'));
var plain = { only: 1 };
out.push(forIn(plain));
Object.prototype.polluted = 'yes';
out.push(forIn(plain), forIn({}));
delete Object.prototype.polluted;
out.push(forIn(plain));
var hiddenProto = Object.create(Object.defineProperty({}, 'inv', { value: 1, enumerable: false }));
hiddenProto.vis = 1;
out.push(forIn(hiddenProto));

// Deleting and adding during for-in.
var live = { a: 1, b: 2, c: 3, d: 4 };
var visited = [];
for (var k in live) { visited.push(k); if (k === 'a') { delete live.c; live.e = 5; } }
out.push(visited.join('/'));
var again = { a: 1, b: 2, c: 3 }, seen2 = [];
for (var k in again) { seen2.push(k); }
out.push(seen2.join('/'));

// Class instances, arrays and strings.
class Point { constructor(x, y) { this.x = x; this.y = y; } }
out.push(Object.keys(new Point(1, 2)).join('/'), forIn(new Point(3, 4)));
out.push(Object.keys([5, 6]).join('/'), forIn([7, 8]), Object.keys('hi').join('/'));

// Many shapes: more names than the cache keeps.
var total = 0, sample = '';
for (var n = 0; n < 3000; n++) {
  var o = {};
  o['f' + n] = 1; o['g' + n] = 2; o['h' + n] = 3; o['i' + n] = 4;
  var ks = Object.keys(o);
  total += ks.length;
  var count = 0;
  for (var key in o) count += o[key];
  total += count;
  if (n === 2999) sample = ks.join('/') + ':' + forIn(o);
}
out.push(total, sample);
var first = {}; first.f0 = 9; first.g0 = 8; first.h0 = 7; first.i0 = 6;
out.push(Object.keys(first).join('/'), forIn(first));
print(out.join(','));
