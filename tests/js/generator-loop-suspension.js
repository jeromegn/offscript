// Generators that suspend before entering a loop, switch or class, and
// loops with empty bodies, keep their scope bookkeeping across suspensions.
function check(value, label) { if (!value) throw new Error(label); }
function values(iterator) {
  var result = [];
  for (var step = iterator.next(); !step.done; step = iterator.next(step.value)) result.push(step.value);
  result.push('return ' + step.value);
  return result.join(',');
}

function* beforeForOf() {
  yield 'start';
  for (var item of ['a', 'b']) yield item;
  for (const empty of [1, 2]) {}
  return 'end';
}
check(values(beforeForOf()) === 'start,a,b,return end', 'for-of after a yield');

function* beforeForIn() {
  yield 0;
  var keys = [];
  for (var key in {x: 1, y: 2}) keys.push(yield key);
  return keys.join('');
}
check(values(beforeForIn()) === '0,x,y,return xy', 'for-in after a yield');

function* beforeSwitch(value) {
  yield 'before';
  switch (value) {
    case 1: { let inner = yield 'one'; return inner; }
    default: return 'other';
  }
}
check(values(beforeSwitch(1)) === 'before,one,return one', 'switch after a yield');

function* beforeClass() {
  yield 1;
  var C = class Named { static get() { return Named.name; } };
  yield C.get();
}
check(values(beforeClass()) === '1,Named,return undefined', 'class expression after a yield');

function* emptyLoops() {
  for (var i = 0; i < 3; i++) {}
  yield i;
  while (i-- > 0) {}
  return i;
}
check(values(emptyLoops()) === '3,return -1', 'empty loop bodies');
console.log('generator loop suspension ok');
