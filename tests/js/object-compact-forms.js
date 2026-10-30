// Objects stay in the compact shape-and-values form (docs/object-model.md)
// across deletion, reflection, large layouts and programs with thousands of
// shapes, and behave exactly as in dictionary form.
function check(value, message) { if (!value) throw new Error('object-compact-forms: ' + message); }
function same(a, b, message) { check(JSON.stringify(a) === JSON.stringify(b), message + ': ' + JSON.stringify(a) + ' vs ' + JSON.stringify(b)); }

// Deletion of the last, a middle and the first key; order after re-adding.
var o = {a: 1, b: 2, c: 3, d: 4};
delete o.d;
same(Object.keys(o), ['a', 'b', 'c'], 'delete the last key');
delete o.b;
same(Object.keys(o), ['a', 'c'], 'delete a middle key');
check(o.b === undefined && !('b' in o) && o.c === 3 && !o.hasOwnProperty('b'), 'deleted key is absent');
o.b = 5;
same(o, {a: 1, c: 3, b: 5}, 're-added key goes last');
delete o.a;
same(o, {c: 3, b: 5}, 'delete the first key');
check(delete o.missing && Object.keys(o).length === 2, 'deleting a missing key');
for (var i = 0; i < 100; i++) { o['t' + (i % 3)] = i; delete o['t' + (i % 3)]; }
same(o, {c: 3, b: 5}, 'repeated add and delete');

// A site that read a slot before a deletion reads the moved value after it.
function readC(x) { return x.c; }
var moved = {a: 1, b: 2, c: 3};
check(readC(moved) === 3, 'site warm');
delete moved.a;
check(readC(moved) === 3 && moved.b === 2, 'slots move on delete');
moved.c = 30;
check(readC(moved) === 30 && JSON.stringify(moved) === '{"b":2,"c":30}', 'writes after delete');

// for-in skips keys deleted during enumeration.
var seen = [], e = {p: 1, q: 2, r: 3, s: 4};
for (var k in e) { seen.push(k); if (k === 'p') { delete e.r; e.t = 5; } }
same(seen, ['p', 'q', 's'], 'for-in after delete');

// Reflection reads without changing behaviour.
var r = {x: 1, y: 2};
same(Object.getOwnPropertyDescriptor(r, 'x'), {value: 1, writable: true, enumerable: true, configurable: true}, 'descriptor');
r.x = 10;
check(Object.getOwnPropertyDescriptor(r, 'x').value === 10, 'descriptor after write');
check(Object.getOwnPropertyDescriptors(r).y.value === 2, 'descriptors');
Object.defineProperty(r, 'x', {value: 11});
same(r, {x: 11, y: 2}, 'defineProperty keeps default attributes');
Object.defineProperty(r, 'y', {writable: false});
try { r.y = 99; } catch (error) { check(error instanceof TypeError, "strict write error"); }
check(r.y === 2 && Object.getOwnPropertyDescriptor(r, 'y').writable === false, 'non-writable after defineProperty');
check(Reflect.set(r, 'x', 12) && r.x === 12 && !Reflect.set(r, 'y', 3), 'Reflect.set');
check(r.propertyIsEnumerable('x') && Object.prototype.hasOwnProperty.call(r, 'y'), 'enumerable and own');
var arr = [1, 2];
arr.name = 'a';
check(Reflect.set(arr, 'name', 'b') && arr.name === 'b', 'Reflect.set on an array property');
var fn = function () {};
fn.tag = 1;
fn.tag = 2;
check(Reflect.set(fn, 'tag', 3) && fn.tag === 3 && Object.getOwnPropertyDescriptor(fn, 'tag').value === 3, 'function properties');
var base = {shared: 1}, child = Object.create(base);
child.shared = 2;
check(child.shared === 2 && base.shared === 1 && Object.keys(child).join() === 'shared', 'shadowing a compact prototype');

// Layouts up to 64 keys stay compact; larger ones still work.
var wide = {};
for (var i = 0; i < 70; i++) wide['w' + i] = i;
check(Object.keys(wide).length === 70 && wide.w0 === 0 && wide.w63 === 63 && wide.w69 === 69, 'wide object');
delete wide.w10;
check(Object.keys(wide).length === 69 && wide.w11 === 11 && !('w10' in wide), 'delete from a wide object');
var literal = {l0: 0, l1: 1, l2: 2, l3: 3, l4: 4, l5: 5, l6: 6, l7: 7, l8: 8, l9: 9, l10: 10, l11: 11,
  l12: 12, l13: 13, l14: 14, l15: 15, l16: 16, l17: 17, l18: 18, l19: 19, l20: 20};
check(Object.keys(literal).length === 21 && literal.l20 === 20 && JSON.stringify(literal).indexOf('"l16":16') > 0, 'wide literal');

// Thousands of shapes: random layouts over names that the program spells.
var names = [];
for (var i = 0; i < 300; i++) names.push('n' + i);
var seed = 1, made = [];
function random(n) { seed = (seed * 1103515245 + 12345) % 2147483648; return seed % n; }
for (var i = 0; i < 6000; i++) {
  var obj = {}, keys = [];
  var count = 1 + random(6);
  for (var j = 0; j < count; j++) {
    var name = names[random(300)];
    if (keys.indexOf(name) < 0) { keys.push(name); obj[name] = i; }
  }
  made.push([obj, keys]);
}
for (var i = 0; i < made.length; i++) {
  var pair = made[i];
  if (Object.keys(pair[0]).join() !== pair[1].join()) throw new Error('layout ' + i);
  if (pair[0][pair[1][0]] !== i) throw new Error('value ' + i);
}
var last = made[made.length - 1][0];
var firstKey = Object.keys(last)[0];
delete last[firstKey];
check(!(firstKey in last), 'delete after many shapes');
// Symbol keys live beside the compact string keys.
var sym = Symbol('s'), sym2 = Symbol('t');
var withSymbols = {x: 1, y: 2};
withSymbols[sym] = 3;
withSymbols.z = 4;
withSymbols[sym2] = 5;
check(Object.keys(withSymbols).join() === 'x,y,z' && withSymbols[sym] === 3 && withSymbols.z === 4, 'symbol and string keys');
check(Reflect.ownKeys(withSymbols).map(String).join() === 'x,y,z,Symbol(s),Symbol(t)', 'ownKeys order');
var assigned = Object.assign({}, withSymbols), spread = {...withSymbols};
check(assigned[sym2] === 5 && spread[sym] === 3 && Reflect.ownKeys(spread).length === 5, 'assign and spread copy symbols');
delete withSymbols[sym];
check(!(sym in withSymbols) && Object.getOwnPropertySymbols(withSymbols).length === 1 && withSymbols.x === 1, 'delete a symbol');
Object.freeze(withSymbols);
check(Object.isFrozen(withSymbols) && !Reflect.set(withSymbols, sym2, 9) && withSymbols[sym2] === 5, 'freeze with symbols');

// `'name' in object` by data offset, through prototypes, proxies and exotics.
var proto = {inherited: 1}, own = Object.create(proto);
own.mine = 2;
var trap = new Proxy({}, {has: function (target, key) { return key === 'yes'; }});
check('mine' in own && 'inherited' in own && !('missing' in own) && 'toString' in own, 'in through prototypes');
check('yes' in trap && !('no' in trap), 'in through a proxy');
check('length' in [] && 'name' in function () {} && 'length' in new String('ab') && 'buffer' in new Uint8Array(1), 'in on exotic objects');
var thrown = false;
try { 'x' in 5; } catch (error) { thrown = error instanceof TypeError; }
check(thrown, 'in on a primitive throws');
console.log('object-compact-forms ok');
