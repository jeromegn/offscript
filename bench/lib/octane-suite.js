// Adapter from Octane's BenchmarkSuite (base.js, or the Zoo's inlined copy of
// it) to the harness contract: setup() runs every benchmark's Setup(), run()
// one run() of each benchmark, check() their TearDown().
var __bench = (function () {
  var benchmarks = [];
  return {
    setup: function () {
      BenchmarkSuite.ResetRNG();
      for (var s = 0; s < BenchmarkSuite.suites.length; s++) {
        var list = BenchmarkSuite.suites[s].benchmarks;
        for (var b = 0; b < list.length; b++) {
          benchmarks.push(list[b]);
          list[b].Setup();
        }
      }
    },
    run: function () {
      var last;
      for (var i = 0; i < benchmarks.length; i++) last = benchmarks[i].run();
      return last;
    },
    check: function () {
      for (var i = 0; i < benchmarks.length; i++) benchmarks[i].TearDown();
      return 'ok:' + benchmarks.length;
    }
  };
})();
