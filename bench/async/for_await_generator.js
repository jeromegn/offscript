// for await over an async generator.
var N = 20000;
(function () {
  var T0 = Date.now();
  async function* source(n) {
    for (var i = 0; i < n; i++) yield i;
  }
  async function run(n) {
    var sum = 0;
    for await (var v of source(n)) sum += v;
    console.log(sum, Date.now() - T0);
  }
  run(N);
})();
