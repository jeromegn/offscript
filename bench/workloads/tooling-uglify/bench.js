// uglify-js minifies a fixed real-world input (Backbone 1.6.0, held in
// __input) with the default compress and mangle passes. The library has no
// browser bundle: its lib files are concatenated into one function, as
// tools/node.js does with `new Function`; `domprops` (property mangling) is empty.
var __bench = (function () {
  function hash(s) {
    var h = 0x811c9dc5;
    for (var i = 0; i < s.length; i++) { h ^= s.charCodeAt(i); h = Math.imul(h, 0x01000193); }
    return h >>> 0;
  }
  return {
    run: function () {
      var result = UglifyJS.minify(__input, { compress: {}, mangle: {}, output: { comments: false } });
      if (result.error) throw result.error;
      return result.code;
    },
    check: function (code) {
      return 'in=' + __input.length + ' out=' + code.length + ' hash=' + hash(code).toString(16);
    }
  };
})();
