function islandStatements(seed) {
  let value = seed;
  var total = 0, key;
  var readers = [];
  for (let item of [1, 2, 3]) {
    if (item === 2) continue;
    readers.push(function() { return item + value; });
    var fromLoop = item;
    total += item;
  }
  for (var fromHeader of [7]) { total += fromHeader; }
  for (key in { a: 1, b: 2 }) { total += key.length; }
  {
    let value = seed + 10;
    try {
      var fromTry = ++value;
      throw value;
    } catch (e) {
      total += e;
      readers.push(function() { return e + value; });
    } finally { value++; }
    total += value;
  }
  try {
    let local = value + 20;
    readers.push(function() { return local; });
  } finally { value++; }
  try {
    class Static { static { var blockOnly = 5; this.x = blockOnly; } }
    var classValue = Static.x;
  } finally {}
  return [typeof blockOnly, classValue, total, fromLoop, fromTry, value, readers[0](), readers[1](), readers[2](), readers[3]()].join(':');
}
for (var i = 0; i < 3; ++i) print(islandStatements(2));
// Outward completion must retain the whole-function fallback.
function returning() { try { return 3; } finally { print('finally'); } }
function outward() { var n = 0; while (++n < 4) { try { if (n === 2) break; } finally { print(n); } } return n; }
print(returning());
print(outward());
function catchVar() {
  try { throw 4; } catch (shadow) { var shadow = 9; print('catch=' + shadow); }
  print(typeof shadow);
}
catchVar();
function iterationValues() {
  var out = [];
  for (var item of arguments) out.push(item === null ? 'null' : typeof item);
  return out.join(':');
}
function patternUndefined() { var same = 8; var [same] = [undefined]; return String(same); }
for (var j = 0; j < 3; ++j) {
  print(iterationValues(null, undefined, 4));
  print(patternUndefined());
}
function spreadReturn(object) { return object.call(...[2, 4]); }
function strictSpread(n, total) {
  'use strict';
  if (n === 0) return total;
  return strictSpread(...[n - 1, total + 1]);
}
for (var k = 0; k < 3; ++k) {
  print(spreadReturn({ base: 8, call: function(a, b) { return this.base + a + b; } }));
  print(strictSpread(20, 0));
}
function fieldOnly(seed) { var value = seed + 7; return class { field = value; }; }
function blockField(seed) { { const value = seed; return class { field = value; }; } }
function loopFields() { var classes = []; for (let i = 0; i < 3; ++i) classes.push(class { field = i; }); return classes; }
var original;
for (var z = 0; z < 3; ++z) {
  var Field = fieldOnly(z), Block = blockField(z);
  if (z === 0) original = Field;
  var classes = loopFields();
  print(new Field().field + ':' + new Block().field + ':' + new classes[0]().field + ':' + new classes[1]().field + ':' + new classes[2]().field);
}
print(new original().field);
function selfClass() { class Self { field = Self; self() { return Self; } } return Self; }
var SelfClass = selfClass();
print(new SelfClass().field === SelfClass);
print(new SelfClass().self() === SelfClass);
print("tier0 statement islands ok");
