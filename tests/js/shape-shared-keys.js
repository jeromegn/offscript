// Shapes along a transition chain share one key array; a branch copies the
// keys before it. Objects that branch at every depth, extend a shape whose
// array a sibling extended, delete keys (rebuilding the shape through the
// transitions), and are enumerated, serialized and read keep their own keys.
function build(keys) { var o = {}; for (var i = 0; i < keys.length; i++) o[keys[i]] = i; return o; }
var chain = ['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', 'j'];
var objects = [];
for (var depth = 0; depth <= chain.length; depth++) {
  var prefix = chain.slice(0, depth);
  objects.push(build(prefix));
  objects.push(build(prefix.concat(['x' + depth])));
  objects.push(build(prefix.concat(['y' + depth, 'z' + depth])));
}
var out = [];
for (var k = 0; k < objects.length; k++) out.push(Object.keys(objects[k]).join(''));
console.log(out.join(' '));
var sum = 0;
for (var k = 0; k < objects.length; k++) for (var key in objects[k]) sum += objects[k][key];
console.log(sum, JSON.stringify(objects[objects.length - 1]));
var long = build(chain.concat(chain.map(function (c) { return c + c; })));
var other = build(chain.slice(0, 5).concat(['q']));
delete long.c; delete long.hh;
console.log(Object.keys(long).join(), long.jj, 'c' in long, Object.keys(other).join(), other.q);
var wide = {}; for (var i = 0; i < 70; i++) wide['w' + i] = i;
console.log(Object.keys(wide).length, wide.w69, JSON.stringify(build(['w0', 'w1', 'p'])));
function P(x, y) { this.x = x; this.y = y; } function Q(x, z) { this.x = x; this.z = z; }
var p = new P(1, 2), q = new Q(3, 4); p.extra = 5;
console.log(Object.keys(p).join(), Object.keys(q).join(), p.y, q.z, p.extra);
