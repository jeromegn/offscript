// queueMicrotask (HTML 8.7): callbacks share the microtask queue with promise
// jobs in FIFO order, receive no arguments, and an exception is reported
// (on stderr) without stopping later microtasks.
var log = [];
var descriptor = Object.getOwnPropertyDescriptor(globalThis, 'queueMicrotask');
if (!descriptor || !descriptor.writable || !descriptor.enumerable || !descriptor.configurable)
  throw new Error('queueMicrotask descriptor');
if (queueMicrotask.length !== 1 || queueMicrotask.name !== 'queueMicrotask')
  throw new Error('queueMicrotask metadata');
var rejected = 0;
[undefined, null, 1, 'f', {}].forEach(function (value) {
  try { queueMicrotask(value); } catch (error) { if (error instanceof TypeError) rejected++; }
});
if (rejected !== 5) throw new Error('queueMicrotask must reject non-callable arguments');
try { new queueMicrotask(function () {}); throw new Error('constructed'); }
catch (error) { if (!(error instanceof TypeError)) throw error; }
if (queueMicrotask(function () {}) !== undefined) throw new Error('queueMicrotask returns undefined');
log.length = 0;
Promise.resolve().then(function () { log.push('p1'); });
queueMicrotask(function () {
  log.push('m1 ' + arguments.length);
  queueMicrotask(function () { log.push('m3'); });
  Promise.resolve().then(function () { log.push('p3'); });
});
queueMicrotask(function () { throw new Error('reported'); });
Promise.resolve().then(function () { log.push('p2'); });
queueMicrotask(function () { 'use strict'; log.push('m2 ' + this); });
(async function () { await null; log.push('a1'); await null; log.push('a2'); })();
log.push('sync');
async function report() {
  for (var i = 0; i < 6; i++) await undefined;
  console.log(log.join(','));
}
report();
