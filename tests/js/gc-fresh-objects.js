// Fresh arrays, strings and objects keep exactly what they were created with,
// and old objects keep the young values stored into them, across the minor
// and full collections that churn runs between (docs/gc-fast-paths.md:
// fresh arrays are initialized without checks, dynamic array sizes are
// checked only on the allocation's slow path, and the generational
// collector's card marks are left out where no collection can intervene).
function check(value, label) { if (!value) throw new Error(label); }
var collect = JAWSM.collectGarbage;

function churn(n) {
  var sink = 0;
  for (var i = 0; i < n; i++) {
    var garbage = { a: i, b: [i, i + 1], c: 'g' + (i & 255) };
    sink += garbage.b.length;
  }
  return sink;
}

// Arrays of every length around the inline-zero and word boundaries, holes,
// numbers, strings and objects.
var ok = true;
for (var len = 0; len < 140; len++) {
  var holes = new Array(len);
  var filled = new Array(len).fill(len);
  var literal = [len, 'x' + len, { len: len }, null, undefined, len + 0.5];
  if (holes.length !== len || filled.length !== len) ok = false;
  for (var i = 0; i < len; i++) {
    if (holes[i] !== undefined || (i in holes) || filled[i] !== len) ok = false;
  }
  if (literal[0] !== len || literal[1] !== 'x' + len || literal[2].len !== len ||
      literal[3] !== null || literal[4] !== undefined || literal[5] !== len + 0.5) ok = false;
  churn(50);
}
print('fresh arrays intact: ' + ok);

// Strings of growing length (backing arrays of every size), kept while
// garbage runs collections.
var strings = [];
var text = '';
for (var i = 0; i < 300; i++) {
  text += String.fromCharCode(97 + i % 26);
  strings.push(text.slice(0));
  if (i % 7 === 0) churn(200);
}
collect();
ok = true;
for (var i = 0; i < strings.length; i++) {
  var s = strings[i];
  if (s.length !== i + 1 || s.charCodeAt(i) !== 97 + i % 26) ok = false;
}
print('strings intact: ' + ok);

// Old objects (collected fully, so promoted) given young values: objects,
// arrays, strings, closures and numbers, then minor collections only.
var old = [];
for (var i = 0; i < 2000; i++) old.push({ slot: null, list: [], fn: null, n: 0 });
collect();
for (var round = 0; round < 6; round++) {
  for (var i = 0; i < old.length; i++) {
    var o = old[i];
    o.slot = { round: round, i: i };
    o.list.push([round, i]);
    o.fn = (function (r, k) { return function () { return r * 10000 + k; }; })(round, i);
    o.n = round * 0.5 + i;
  }
  churn(5000);
}
ok = true;
for (var i = 0; i < old.length; i++) {
  var o = old[i];
  if (o.slot.round !== 5 || o.slot.i !== i || o.list.length !== 6 || o.list[5][1] !== i ||
      o.fn() !== 50000 + i || o.n !== 2.5 + i) ok = false;
}
print('young values in old objects intact: ' + ok);

// A large array (allocated in the old space directly) filled right after
// its creation, then collections.
var large = new Array(40000);
var young = { mark: 7 };
for (var i = 0; i < large.length; i++) large[i] = young;
churn(20000);
ok = large.length === 40000;
for (var i = 0; i < large.length; i++) if (large[i].mark !== 7) ok = false;
print('large fresh array intact: ' + ok);

// Objects built and then modified before any call.
var built = [];
for (var i = 0; i < 5000; i++) {
  var p = { x: i, y: null };
  p.y = { back: i };
  built.push(p);
}
churn(10000);
collect();
ok = true;
for (var i = 0; i < built.length; i++) if (built[i].y.back !== i || built[i].x !== i) ok = false;
print('modified fresh objects intact: ' + ok);
