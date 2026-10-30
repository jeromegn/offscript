// terser minifies a fixed real-world input (Backbone 1.6.0, held in __input)
// with the default compress and mangle passes. The bundle's CommonJS branch
// requires @jridgewell/source-map, which only source-map output needs, so the
// workload hands it an empty object.
var __bench = (function () {
  function hash(s) {
    var h = 0x811c9dc5;
    for (var i = 0; i < s.length; i++) { h ^= s.charCodeAt(i); h = Math.imul(h, 0x01000193); }
    return h >>> 0;
  }
  return {
    run: function () {
      var result = Terser.minify_sync(__input, {
        compress: { passes: 1 }, mangle: true, format: { comments: false }
      });
      if (result.error) throw result.error;
      return result.code;
    },
    check: function (code) {
      return 'in=' + __input.length + ' out=' + code.length + ' hash=' + hash(code).toString(16);
    }
  };
})();
