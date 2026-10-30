// Property additions follow shared shape transitions, now with a most-recent
// child per shape. Alternating, diverging and overflowing transitions must
// keep each object's own keys, values and order.
function check(value, label) { if (!value) throw new Error(label); }

function Point(x, y) { this.x = x; this.y = y; }
function Swapped(x, y) { this.y = y; this.x = x; }
var points = [];
for (var i = 0; i < 50; i++) points.push(i % 2 ? new Point(i, -i) : new Swapped(i, -i));
for (var j = 0; j < points.length; j++) {
    var p = points[j];
    check(p.x === j && p.y === -j, 'values ' + j);
    check(Object.keys(p).join() === (j % 2 ? 'x,y' : 'y,x'), 'order ' + j);
}

// Alternate children of one parent shape: a then b, a then c.
var made = [];
for (var k = 0; k < 40; k++) {
    var o = { a: k };
    if (k % 3 === 0) o.b = k; else if (k % 3 === 1) o.c = k; else { o.c = k; o.b = -k; }
    made.push(o);
}
for (var m = 0; m < made.length; m++) {
    var q = made[m], expected = m % 3 === 0 ? 'a,b' : m % 3 === 1 ? 'a,c' : 'a,c,b';
    check(Object.keys(q).join() === expected, 'diverging order ' + m + ': ' + Object.keys(q).join());
    check(q.a === m && (m % 3 === 1 || q.b === (m % 3 === 0 ? m : -m)), 'diverging values ' + m);
}

// More properties than a compact layout holds, then deletion.
var wide = {};
for (var n = 0; n < 24; n++) wide['p' + n] = n;
check(Object.keys(wide).length === 24 && wide.p23 === 23 && wide.p0 === 0, 'wide object');
delete wide.p3;
wide.p3 = 'again';
check(Object.keys(wide)[23] === 'p3' && wide.p3 === 'again', 'deleted key re-added last');

// Many distinct shapes from computed names.
var shapes = [];
for (var s = 0; s < 700; s++) { var r = {}; r['k' + s] = s; r.tail = -s; shapes.push(r); }
for (var t = 0; t < shapes.length; t += 37) check(shapes[t]['k' + t] === t && shapes[t].tail === -t && Object.keys(shapes[t])[1] === 'tail', 'many shapes ' + t);
print('shape transitions ok');
