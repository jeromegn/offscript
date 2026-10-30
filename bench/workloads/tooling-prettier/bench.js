// prettier's standalone build formats a fixed real-world input (Backbone
// 1.6.0, held in __input) with the babel parser and the estree printer. The
// API is async; the work is parse, comment attachment, doc building and printing.
var __bench = (function () {
  function hash(s) {
    var h = 0x811c9dc5;
    for (var i = 0; i < s.length; i++) { h ^= s.charCodeAt(i); h = Math.imul(h, 0x01000193); }
    return h >>> 0;
  }
  return {
    run: function () {
      return prettier.format(__input, { parser: 'babel', plugins: [prettierBabel, prettierEstree] });
    },
    check: function (text) {
      return 'in=' + __input.length + ' out=' + text.length + ' hash=' + hash(text).toString(16);
    }
  };
})();
