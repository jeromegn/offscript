// Promise.prototype.finally keeps the jobs, order and lookups of the
// specification's closure form. Every case runs against that form, written
// here in JavaScript, with a job counter beside it.
var nativeThen = Promise.prototype.then;
var nativeFinally = Promise.prototype.finally;
function reference(onFinally) {
  return this.then(function (value) {
    var result = onFinally();
    return Promise.resolve(result).then(function () { return value; });
  }, function (reason) {
    var result = onFinally();
    return Promise.resolve(result).then(function () { throw reason; });
  });
}
var token = { name: 'token' };
function later(settle, value) {
  return new Promise(function (resolve, reject) {
    Promise.resolve().then(function () { (settle ? resolve : reject)(value); });
  });
}
var sources = {
  fulfilled: function () { return Promise.resolve(token); },
  rejected: function () { return Promise.reject(token); },
  undefinedValue: function () { return Promise.resolve(); },
  pendingFulfilled: function () { return later(true, 1); },
  pendingRejected: function () { return later(false, 2); }
};
var callbacks = {
  nothing: function () {},
  value: function () { return 7; },
  promise: function () { return Promise.resolve(8); },
  pending: function () { return later(true, 9); },
  rejection: function () { return Promise.reject('replaced'); },
  thrown: function () { throw 'thrown'; },
  thenable: function () { return { then: function (ok) { ok('t'); } }; },
  badThenable: function () { return { get then() { throw 'getter'; } }; }
};
function show(value) { return value === token ? 'token' : String(value); }
async function run(finallyMethod, source, callback) {
  var log = [];
  var child = finallyMethod.call(source(), function () {
    log.push('call:' + arguments.length);
    return callback();
  });
  nativeThen.call(child, function (v) { log.push('ok ' + show(v)); }, function (e) { log.push('bad ' + show(e)); });
  for (var i = 0; i < 14; i++) { await undefined; log.push(i); }
  return log.join(' ');
}
var failures = 0, cases = 0;
function same(name, actual, expected) {
  cases++;
  if (actual !== expected) { failures++; console.log(name + '\n  got  ' + actual + '\n  want ' + expected); }
}
async function matrix(label) {
  for (var s in sources) for (var c in callbacks) {
    same(label + ' ' + s + ' ' + c, await run(nativeFinally, sources[s], callbacks[c]), await run(reference, sources[s], callbacks[c]));
  }
}
(async function () {
  await matrix('plain');

  // An outcome that gains a `then` while finally runs is read again.
  var outcome = {}, reads = 0;
  var held = nativeFinally.call(Promise.resolve(outcome), function () {
    Object.defineProperty(outcome, 'then', { configurable: true, get: function () { reads++; return undefined; } });
  });
  same('outcome identity', String(await held === outcome), 'true');
  // Once for the thunk's promise, once for finally's own.
  same('outcome lookups', String(reads), '2');

  // Subclasses and own properties use the general steps.
  class Sub extends Promise {}
  same('subclass', String(nativeFinally.call(Sub.resolve(1), function () {}) instanceof Sub), 'true');
  var own = Promise.resolve(1), args = [];
  own.then = function (a, b) { args.push(typeof a, a.length, a === b, typeof b); return 'own result'; };
  same('own then', nativeFinally.call(own, function () {}) + ' ' + args, 'own result function,1,false,function');
  same('generic receiver', nativeFinally.call({ then: function () { return 'generic'; } }, function () {}), 'generic');
  var passed = Promise.resolve(3);
  passed.then = function (a, b) { return a === 5 && b === 5; };
  same('not callable', String(nativeFinally.call(passed, 5)), 'true');
  var error = '';
  try { nativeFinally.call(null, function () {}); } catch (e) { error = e.name; }
  same('receiver', error, 'TypeError');

  // onFinally replaces `then`: the remaining lookup must find the new one.
  // This turns the runtime's fast paths off for good, so it comes last.
  var seen = [];
  var replaced = nativeFinally.call(Promise.resolve('kept'), function () {
    Promise.prototype.then = function (a, b) { seen.push(typeof a + ' ' + typeof b); return nativeThen.call(this, a, b); };
  });
  var kept;
  nativeThen.call(replaced, function (v) { kept = v; });
  for (var i = 0; i < 14; i++) await undefined;
  Promise.prototype.then = nativeThen;
  same('replaced then', kept + ', ' + seen[0], 'kept, function undefined');
  await matrix('after replacement');
  console.log(failures === 0 ? 'ok ' + cases : failures + ' failed');
})();
