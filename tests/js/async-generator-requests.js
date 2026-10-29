// Async generator request queue, await/yield/return completions and
// intrinsic shape. Output is printed after the microtask queue drains.
var log = [];
function show(label) {
  return function (result) { log.push(label + ' ' + JSON.stringify(result)); };
}
function fail(label) {
  return function (error) { log.push(label + ' threw ' + (error && error.message || error)); };
}

async function* counter(start) {
  log.push('body ' + start);
  var received = yield start;
  log.push('received ' + received);
  var awaited = await Promise.resolve(received * 2);
  try {
    yield Promise.resolve(awaited);
  } finally {
    log.push('cleanup');
  }
  return start + 100;
}

// Requests queue while the body is running and settle in order.
var it = counter(1);
log.push('created');
it.next('ignored').then(show('a'));
it.next(5).then(show('b'));
it.next().then(show('c'));
it.next().then(show('d'));

// return() while suspended at a yield awaits its operand and runs finally.
var early = counter(10);
early.next().then(function (r) {
  show('e')(r);
  return early.return(Promise.resolve('stop'));
}).then(show('f'));

// return() and throw() before the body starts never run it.
counter(20).return('unstarted').then(show('g'));
counter(30).throw(new Error('unstarted')).then(show('h'), fail('h'));

// A rejected `return` operand is thrown inside the body, at the return.
async function* guarded() {
  try {
    return Promise.reject(new Error('rejected return'));
  } catch (error) {
    yield 'caught ' + error.message;
  }
  return 'after';
}
var g = guarded();
g.next().then(show('i'));
g.next().then(show('j'));

// throw() resumes inside the body; awaits work inside catch blocks.
async function* handler() {
  try {
    yield 'ready';
  } catch (error) {
    var value = await Promise.resolve(error + '!');
    yield value;
  }
}
var h = handler();
h.next().then(function () { return h.throw('boom'); }).then(show('k'));

// Brand checks reject instead of throwing.
var proto = Object.getPrototypeOf(counter.prototype);
proto.next.call({}).then(show('l'), function (error) { log.push('l ' + (error instanceof TypeError)); });

var functionProto = Object.getPrototypeOf(counter);
log.push('shape ' + [
  Object.prototype.toString.call(it),
  functionProto[Symbol.toStringTag],
  functionProto.prototype === proto,
  proto.constructor === functionProto,
  Object.getPrototypeOf(proto)[Symbol.asyncIterator].call(it) === it,
  Object.getPrototypeOf(it) === counter.prototype,
  Object.getPrototypeOf(counter.prototype) === proto,
  proto.next.length, proto.next.name, typeof proto.return, typeof proto.throw,
].join(','));

Promise.resolve().then(function () {}).then(function () {}).then(function () {})
  .then(function () {}).then(function () {}).then(function () {}).then(function () {})
  .then(function () { console.log(log.join('\n')); });
