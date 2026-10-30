// Async generator yield* delegation: forwarded next/throw/return, awaited
// delegate results, sync iterables, missing methods and protocol errors.
var log = [];
function record(label) {
  return function (r) { log.push(label + ' ' + JSON.stringify(r)); };
}
function failed(label) {
  return function (e) { log.push(label + ' threw ' + (e instanceof TypeError ? 'TypeError' : e && e.message || e)); };
}

async function* inner() {
  var received = yield 'i1';
  log.push('inner received ' + received);
  try { yield 'i2'; } catch (error) { log.push('inner caught ' + error); yield 'i3'; }
  finally { log.push('inner finally'); }
  return 'inner result';
}
async function* outer() {
  yield* inner();
  yield* [Promise.resolve('s1'), 's2'];
  return 'outer result';
}

var manual = {
  calls: 0,
  next: function (value) {
    log.push('manual next ' + arguments.length + ' ' + value);
    return {value: Promise.resolve('unawaited'), done: this.calls++ > 0};
  }
};
manual[Symbol.asyncIterator] = function () { return this; };
async function* viaManual() { yield* manual; }

var noThrow = {
  next: function () { return {value: 1, done: false}; },
  return: function () { log.push('noThrow return'); return {}; }
};
noThrow[Symbol.asyncIterator] = function () { return this; };
async function* viaNoThrow() { yield* noThrow; }

var noReturn = { next: function () { return {value: 1, done: false}; } };
noReturn[Symbol.asyncIterator] = function () { return this; };
async function* viaNoReturn() { yield* noReturn; }

var bad = {};
bad[Symbol.asyncIterator] = function () { return {next: function () { return 1; }}; };
async function* viaBad() { yield* bad; }

var it = outer();
it.next('ignored').then(record('a'))
  .then(function () { return it.next('x'); }).then(record('b'))
  .then(function () { return it.throw('t'); }).then(record('c'))
  .then(function () { return it.next(); }).then(record('d'))
  .then(function () { return it.next(); }).then(record('e'))
  .then(function () { return it.next(); }).then(record('f'))
  .then(function () { return it.next(); }).then(record('g'))
  .then(function () {
    var early = outer();
    return early.next().then(function () { return early.return(Promise.resolve('early')); }).then(record('h'));
  })
  .then(function () {
    var m = viaManual();
    return m.next().then(function (r) {
      log.push('i ' + (r.value instanceof Promise) + ' ' + r.done);
      return m.next('second');
    }).then(record('j'));
  })
  .then(function () {
    var t = viaNoThrow();
    return t.next().then(function () { return t.throw('nope'); }).then(record('k'), failed('k'));
  })
  .then(function () {
    var r = viaNoReturn();
    return r.next().then(function () { return r.return('kept'); }).then(record('l'));
  })
  .then(function () { return viaBad().next().then(record('m'), failed('m')); })
  .then(function () { console.log(log.join('\n')); }, function (e) { console.log('unexpected ' + e); });
