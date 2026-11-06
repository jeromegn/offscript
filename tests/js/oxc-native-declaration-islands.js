// Declaration islands must initialize the owner's cells before source use.
// Astral prefix checks the source-plan coordinates: 🧪
function eq(a, b) { if (a !== b) throw new Error(String(a) + ' !== ' + String(b)); }
function make(seed) {
  var before = [values, later, laterValues];
  let captured = seed;
  function* values(n = captured) { yield n; return values; }
  async function later(n = captured) { return n; }
  async function* laterValues(n = captured) { yield n; }
  captured += 10;
  return [before, values, later, laterValues];
}
var saved;
function checkLater(n) { eq(n, 13); }
function checkLaterValue(r) { eq(r.value, 13); eq(r.done, false); }
for (var i = 0; i < 4; ++i) {
  var functions = make(3);
  eq(functions[0][0], functions[1]);
  eq(functions[0][1], functions[2]);
  eq(functions[0][2], functions[3]);
  eq(functions[1].name, 'values');
  eq(functions[2].name, 'later');
  eq(functions[3].name, 'laterValues');
  eq(functions[1].length, 0);
  var iterator = functions[1]();
  eq(iterator.next().value, 13);
  eq(iterator.next().value, functions[1]);
  functions[2]().then(checkLater);
  functions[3]().next().then(checkLaterValue);
  if (i === 0) saved = functions;
}
eq(saved[1]().next().value, 13);
eq(saved[1].toString().indexOf('function* values'), 0);
eq(saved[2].toString().indexOf('async function later'), 0);
eq(saved[3].toString().indexOf('async function* laterValues'), 0);
function makeArrow(seed) {
  var receiver = this;
  return async (n = arguments[0]) => { eq(this, receiver); return seed + n; };
}
function checkArrow(n) { eq(n, 6); }
var arrows = [];
for (var i = 0; i < 4; ++i) {
  var arrow = makeArrow.call({ value: i }, 3);
  eq(Object.hasOwn(arrow, 'prototype'), false);
  arrow().then(checkArrow);
  arrows.push(arrow);
}
arrows[0]().then(checkArrow);
var home = {
  __proto__: { value: 10 },
  make(seed) { return async () => super.value + seed; }
};
function checkSuper(n) { eq(n, 13); }
var superArrows = [];
for (var i = 0; i < 4; ++i) {
  var arrow = home.make(3);
  arrow().then(checkSuper);
  superArrows.push(arrow);
}
superArrows[0]().then(checkSuper);
print('oxc declaration islands ok');
