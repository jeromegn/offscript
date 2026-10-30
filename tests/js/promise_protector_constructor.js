// Promise protector: Promise.prototype.constructor read by Await's
// PromiseResolve and by then's SpeciesConstructor, patched in place,
// redefined as an accessor, and shadowed by an instance's own property.
var log = [];
var originalThen = Promise.prototype.then;
async function clock(n) { for (var i = 1; i <= n; i++) { await undefined; log.push(i); } }
async function wait(n) { for (var i = 0; i < n; i++) await undefined; }
var p = Promise.resolve('p');
async function stage1() {
  // An in-place data write: await sees a foreign constructor and adopts p
  // through a new promise, which takes two more ticks.
  async function x() { log.push('x ' + await p); }
  x();
  Promise.prototype.constructor = Object;
  async function y() { log.push('y ' + await p); }
  y();
  clock(4);
  await wait(6);
  console.log(log.join(','));
  log = [];
  Promise.prototype.constructor = Promise;
  async function z() { log.push('z ' + await p); }
  z();
  clock(2);
  await wait(3);
  console.log(log.join(','));
}
async function stage2() {
  await wait(12);
  log = [];
  // An accessor: each PromiseResolve and SpeciesConstructor calls it.
  Object.defineProperty(Promise.prototype, 'constructor', {
    configurable: true,
    get: function () { log.push('ctor'); return Promise; }
  });
  async function slow() { log.push('slow ' + await p); }
  slow();
  originalThen.call(p, function (v) { log.push('then ' + v); });
  clock(3);
  await wait(4);
  console.log(log.join(','));
  Object.defineProperty(Promise.prototype, 'constructor', {
    configurable: true, writable: true, value: Promise
  });
}
async function stage3() {
  await wait(20);
  log = [];
  // Own properties on one promise affect only that promise.
  var q = Promise.resolve('q');
  q.constructor = Object;
  var r = Promise.resolve('r');
  r.then = function (resolve) { log.push('own then'); resolve('own'); };
  async function a() { log.push('a ' + await p); }
  async function b() { log.push('b ' + await q); }
  async function c() { log.push('c ' + await r); }
  async function d() { return r; }
  a(); b(); c();
  originalThen.call(d(), function (v) { log.push('d ' + v); });
  clock(5);
  await wait(7);
  console.log(log.join(','));
}
stage1();
stage2();
stage3();
