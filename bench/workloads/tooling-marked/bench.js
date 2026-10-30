// marked renders a fixed real-world markdown document (Terser's README.md and
// CHANGELOG.md, held in __input) to HTML: headings, nested lists, tables,
// fenced code and a lot of inline code, emphasis and links.
var __bench = (function () {
  function hash(s) {
    var h = 0x811c9dc5;
    for (var i = 0; i < s.length; i++) { h ^= s.charCodeAt(i); h = Math.imul(h, 0x01000193); }
    return h >>> 0;
  }
  return {
    run: function () {
      return marked.parse(__input, { gfm: true });
    },
    check: function (html) {
      return 'in=' + __input.length + ' out=' + html.length + ' hash=' + hash(html).toString(16);
    }
  };
})();
