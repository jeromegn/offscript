// for await over a synchronous array (AsyncFromSyncIterator).
var N = 20000;
(function () {
  var items = [];
  for (var i = 0; i < N; i++) items.push(i);
  var T0 = Date.now();
  async function run() {
    var sum = 0;
    for await (var v of items) sum += v;
    console.log(sum, Date.now() - T0);
  }
  run();
})();
