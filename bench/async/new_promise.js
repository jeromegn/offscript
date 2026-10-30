// new Promise with an executor that resolves synchronously, then awaited.
var N = 20000;
(function () {
  var T0 = Date.now();
  async function run(n) {
    var sum = 0;
    for (var i = 0; i < n; i++) sum += await new Promise(function (resolve) { resolve(1); });
    console.log(sum, Date.now() - T0);
  }
  run(N);
})();
