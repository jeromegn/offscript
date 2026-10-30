// Many async functions awaiting concurrently, so their resumptions interleave.
var N = 20000;
(function () {
  var T0 = Date.now();
  var K = 100, done = 0, live = K;
  async function worker(n) {
    var sum = 0;
    for (var i = 0; i < n; i++) sum += await i;
    done += sum;
    if (--live === 0) console.log(done, Date.now() - T0);
  }
  for (var k = 0; k < K; k++) worker(N / K);
})();
