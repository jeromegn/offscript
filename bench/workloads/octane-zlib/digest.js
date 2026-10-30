// The benchmark neuters the program's printf; the replace in workload.json
// makes it store the two numbers of its "sizes: %d,%d" line (input and
// compressed bytes) in __zlib_digest, which the digest reports.
var __zlib_digest;
(function () {
  var inner = __bench;
  __bench = {
    setup: inner.setup,
    run: inner.run,
    check: function (last) {
      inner.check(last);
      return 'sizes:' + __zlib_digest;
    }
  };
})();
