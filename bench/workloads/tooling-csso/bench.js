// csso minifies a fixed real-world stylesheet (Bootstrap 5.3.3's
// bootstrap.css, held in __input): css-tree parse, csso's compress and
// restructure passes, then generate. The dist file is an IIFE that defines
// the global `csso`.
var __bench = (function () {
  function hash(s) {
    var h = 0x811c9dc5;
    for (var i = 0; i < s.length; i++) { h ^= s.charCodeAt(i); h = Math.imul(h, 0x01000193); }
    return h >>> 0;
  }
  return {
    run: function () {
      return csso.minify(__input, { restructure: true, comments: false }).css;
    },
    check: function (css) {
      return 'in=' + __input.length + ' out=' + css.length + ' hash=' + hash(css).toString(16);
    }
  };
})();
