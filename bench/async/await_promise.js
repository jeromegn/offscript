// Await of an already-resolved native promise in a loop.
var N = 20000;
(function () {
  var T0 = Date.now();
  async function run(n) {
    var p = Promise.resolve(1), sum = 0;
    for (var i = 0; i < n; i++) sum += await p;
    console.log(sum, Date.now() - T0);
  }
  run(N);
})();
