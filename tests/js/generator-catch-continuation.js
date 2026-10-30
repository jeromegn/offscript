// A generator resumed inside a catch block continues there; it must not
// re-enter the protected try body.
function check(value, label) { if (!value) throw new Error(label); }
function result(step) { return JSON.stringify(step); }

function* afterThrow() {
  try { yield 0; return 'try'; } catch (error) { var resumed = yield error; return 'catch ' + resumed; }
}
var it = afterThrow();
check(result(it.next()) === '{"value":0,"done":false}', 'first yield');
check(result(it.throw(1)) === '{"value":1,"done":false}', 'yield inside catch');
check(result(it.next(7)) === '{"value":"catch 7","done":true}', 'catch continuation');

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
check(result(it.next('b')) === '{"value":"a,after inner,b","done":true}', 'nested catch continuation');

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
check(result(it.next(4)) === '{"value":7,"done":true}', 'loop inside catch');
console.log('generator catch continuation ok');
