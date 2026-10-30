// Atomics.waitAsync and timers settle as tasks once the job queue is empty,
// in deadline order (docs/atomics.md).
var i32 = new Int32Array(new SharedArrayBuffer(16));
var log = [];
var r = Atomics.waitAsync(i32, 0, 1);
log.push(r.async + ':' + r.value);
r = Atomics.waitAsync(i32, 0, 0, 0);
log.push(r.async + ':' + r.value);
var timed = Atomics.waitAsync(i32, 0, 0, 20);
log.push(timed.async + ':' + (timed.value instanceof Promise));
timed.value.then(function (v) { log.push('timed:' + v); });
Atomics.waitAsync(i32, 1, 0).value.then(function (v) { log.push('notified:' + v); });
log.push('woken:' + Atomics.notify(i32, 1));
Promise.resolve().then(function () { log.push('job'); });
// Nothing can wake this one; it does not keep the program alive.
Atomics.waitAsync(i32, 2, 0);
setTimeout(function () { log.push('timer10'); }, 10);
setTimeout(function () { log.push('timer0'); Promise.resolve().then(function () { log.push('timer0-job'); }); }, 0);
setTimeout(function () { print(log.join(' ')); }, 30);
