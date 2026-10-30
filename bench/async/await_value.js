// Await of non-promise values in a loop.
var N = 20000;
(function () {
  var T0 = Date.now();
  async function run(n) {
    var sum = 0;
    for (var i = 0; i < n; i++) sum += await i;
    console.log(sum, Date.now() - T0);
  }
  run(N);
})();
