// Calls of an async function that awaits once and returns a value, awaited
// by the caller: two awaits, one async function start and one settlement.
var N = 20000;
(function () {
  var T0 = Date.now();
  async function add(a, b) { await null; return a + b; }
  async function run(n) {
    var sum = 0;
    for (var i = 0; i < n; i++) sum = await add(sum, 1);
    console.log(sum, Date.now() - T0);
  }
  run(N);
})();
