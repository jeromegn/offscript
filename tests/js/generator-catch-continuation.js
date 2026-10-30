// A generator resumed inside a catch block continues there; it must not
// re-enter the protected try body.
function check(value, label) { if (!value) throw new Error(label); }
function result(step) { return JSON.stringify(step); }

function* afterThrow() {
  try { yield 0; return 'try'; } catch (error) { var resumed = yield error; return 'catch ' + resumed; }
}
var it = afterThrow();
check(result(it.next()) === '{"done":false,"value":0}', 'first yield');
check(result(it.throw(1)) === '{"done":false,"value":1}', 'yield inside catch');
check(result(it.next(7)) === '{"done":true,"value":"catch 7"}', 'catch continuation');

function* nested() {
  var log = [];
  try {
    try { throw 'inner'; } catch (error) { log.push(yield error); }
    log.push('after inner');
    throw 'outer';
  } catch (error) {
    log.push(yield error);
  }
  return log.join(',');
}
it = nested();
check(it.next().value === 'inner', 'inner catch yield');
check(it.next('a').value === 'outer', 'outer catch yield');
check(result(it.next('b')) === '{"done":true,"value":"a,after inner,b"}', 'nested catch continuation');

function* loopInCatch() {
  var total = 0;
  try { throw 3; } catch (count) {
    for (var i = 0; i < count; i++) total += yield i;
  }
  return total;
}
it = loopInCatch();
it.next();
it.next(1);
it.next(2);
check(result(it.next(4)) === '{"done":true,"value":7}', 'loop inside catch');
console.log('generator catch continuation ok');
