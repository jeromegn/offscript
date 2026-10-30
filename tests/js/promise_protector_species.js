// Promise protector: Promise[Symbol.species] and an instance's prototype.
var log = [];
var originalThen = Promise.prototype.then;
async function clock(n) { for (var i = 1; i <= n; i++) { await undefined; log.push(i); } }
async function wait(n) { for (var i = 0; i < n; i++) await undefined; }
var p = Promise.resolve('p');
class Sub extends Promise {
  constructor(executor) { log.push('Sub'); super(executor); }
}
async function stage1() {
  var original = Object.getOwnPropertyDescriptor(Promise, Symbol.species);
  Object.defineProperty(Promise, Symbol.species, {
    configurable: true,
    get: function () { log.push('species'); return Sub; }
  });
  var child = p.then(function (v) { log.push('then ' + v); });
  log.push(child instanceof Sub);
  async function e() { log.push('e ' + await p); }
  e();
  clock(3);
  await wait(4);
  console.log(log.join(','));
  Object.defineProperty(Promise, Symbol.species, original);
  log = [];
  child = p.then(function (v) { log.push('then ' + v); });
  log.push(child instanceof Sub);
  await wait(2);
  console.log(log.join(','));
}
async function stage2() {
  await wait(10);
  log = [];
  var q = Promise.resolve('q');
  var proto = Object.create(Promise.prototype);
  proto.then = function (resolve) { log.push('proto then'); resolve('via proto'); };
  Object.setPrototypeOf(q, proto);
  async function h() { return q; }
  originalThen.call(h(), function (v) { log.push('h ' + v); });
  async function k() { log.push('k ' + await q); }
  k();
  clock(3);
  await wait(5);
  console.log(log.join(','));
}
stage1();
stage2();
