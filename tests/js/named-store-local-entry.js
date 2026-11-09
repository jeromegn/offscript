// Named stores in a unit's small functions call the unit's own store entry
// (src/lookups.rs, `local_store_entry`): an existing compact own data
// property at the cell's slot hint; adds go to the runtime's add path
// (`fs_set_property_add_at`), everything else to its miss.
"use strict";
function eq(a, b, m) { if (!Object.is(a, b)) throw new Error(m + ': ' + a + ' !== ' + b); }
function setX(o, v) { o.x = v; }
function Point(x, y) { this.x = x; this.y = y; }

var p = { x: 0, y: 0 };
for (var r = 0; r < 50; r++) { setX(p, r); eq(p.x, r, 'own ' + r); }
// Adds, recorded per shape, then the add target growing its values array.
for (var r = 0; r < 50; r++) { var q = { y: r }; setX(q, r); eq(q.x, r, 'add ' + r); eq(Object.keys(q).join(), 'y,x', 'order ' + r); }
for (var r = 0; r < 50; r++) { var pt = new Point(r, r + 1); eq(pt.x + pt.y, 2 * r + 1, 'constructor ' + r); }
var wide = {}; for (var k = 0; k < 10; k++) wide['w' + k] = k;
setX(wide, 5); eq(wide.x, 5, 'add past initial capacity');
// A prototype setter or read-only inherited property intercepts an add.
var seen = null; var withSetter = Object.create({ set x(v) { seen = v; } });
setX(withSetter, 7); eq(seen, 7, 'inherited setter'); eq(Object.keys(withSetter).length, 0, 'no own add');
var ro = Object.create(Object.defineProperty({}, 'x', { value: 1, writable: false }));
var threw = false; try { setX(ro, 2); } catch (e) { threw = e instanceof TypeError; }
eq(threw, true, 'inherited read-only throws in strict code'); eq(ro.x, 1, 'read-only kept');
// Dictionaries, accessors, frozen and non-extensible receivers.
var dict = { x: 0 }; for (var k = 0; k < 64; k++) dict['k' + k] = k; delete dict.k2;
for (var r = 0; r < 20; r++) { setX(dict, r); eq(dict.x, r, 'dictionary ' + r); }
var own = { get x() { return 3; }, set x(v) { seen = v * 2; } };
setX(own, 4); eq(seen, 8, 'own setter');
var frozen = Object.freeze({ x: 1 }); threw = false;
try { setX(frozen, 2); } catch (e) { threw = e instanceof TypeError; }
eq(threw, true, 'frozen throws'); eq(frozen.x, 1, 'frozen kept');
var sealedEmpty = Object.preventExtensions({ y: 1 }); threw = false;
try { setX(sealedEmpty, 2); } catch (e) { threw = e instanceof TypeError; }
eq(threw, true, 'non-extensible add throws');
var arr = [1, 2]; setX(arr, 9); eq(arr.x, 9, 'array named store');
var fn = function () {}; setX(fn, 10); eq(fn.x, 10, 'function store');
threw = false; try { setX(undefined, 1); } catch (e) { threw = e instanceof TypeError; }
eq(threw, true, 'undefined receiver throws');
threw = false; try { setX('str', 1); } catch (e) { threw = e instanceof TypeError; }
eq(threw, true, 'primitive store throws in strict code');
if (typeof Proxy === 'function') {
  var trapped = null; setX(new Proxy({}, { set: function (t, k, v) { trapped = v; return true; } }), 11);
  eq(trapped, 11, 'proxy set');
}
print('named store local entry ok');
