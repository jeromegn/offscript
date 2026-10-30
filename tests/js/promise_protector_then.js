// Promise protector: patching Promise.prototype.then while jobs are pending.
// Await never looks up `then`; resolving with a promise must call the patch.
var log = [];
var originalThen = Promise.prototype.then;
async function clock(n) { for (var i = 1; i <= n; i++) { await undefined; log.push(i); } }
var p = Promise.resolve('p');
async function before() { var v = await p; log.push('before ' + v); }
before();
clock(6);
Promise.prototype.then = function (a, b) {
  log.push('patched then');
  return originalThen.call(this, a, b);
};
async function awaiter() { var v = await p; log.push('await ' + v); }
awaiter();
async function returner() { return p; }
originalThen.call(returner(), function (v) { log.push('returned ' + v); });
// Delete it: resolution then finds no `then` and fulfills with the promise.
async function report() {
  for (var i = 0; i < 8; i++) await undefined;
  console.log(log.join(','));
  log = [];
  delete Promise.prototype.then;
  var q = Promise.resolve('q');
  async function plain() { return q; }
  originalThen.call(plain(), function (v) { log.push('plain ' + (v === q)); });
  async function waits() { log.push('waits ' + await q); }
  waits();
  clock(2);
  for (var j = 0; j < 4; j++) await undefined;
  console.log(log.join(','));
  // Restored: the protector stays off, and the generic path takes two
  // extra ticks for a resolution with a promise, exactly as before.
  log = [];
  Promise.prototype.then = originalThen;
  async function again() { return q; }
  again().then(function (v) { log.push('again ' + v); });
  clock(4);
  for (var k = 0; k < 6; k++) await undefined;
  console.log(log.join(','));
}
report();
