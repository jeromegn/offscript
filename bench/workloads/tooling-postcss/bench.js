// postcss parses a fixed real-world stylesheet (Bootstrap 5.3.3's
// bootstrap.css, held in __input), a plugin walks every rule and declaration
// and edits the tree (drops comments, lower-cases hex colours, adds a
// -webkit- twin of some properties), and the tree is printed back to CSS.
var __bench = (function () {
  function hash(s) {
    var h = 0x811c9dc5;
    for (var i = 0; i < s.length; i++) { h ^= s.charCodeAt(i); h = Math.imul(h, 0x01000193); }
    return h >>> 0;
  }
  var stats;
  var plugin = {
    postcssPlugin: 'bench-plugin',
    Once: function (root) {
      stats = { rules: 0, decls: 0, atRules: 0, comments: 0, cloned: 0 };
      root.walk(function (node) {
        if (node.type === 'rule') stats.rules++;
        else if (node.type === 'atrule') stats.atRules++;
        else if (node.type === 'comment') { stats.comments++; node.remove(); }
        else if (node.type === 'decl') {
          stats.decls++;
          if (node.value.indexOf('#') !== -1) {
            node.value = node.value.replace(/#[0-9A-Fa-f]{3,8}\b/g, function (m) { return m.toLowerCase(); });
          }
          if (node.prop === 'user-select' || node.prop === 'appearance' || node.prop === 'transform') {
            node.cloneBefore({ prop: '-webkit-' + node.prop });
            stats.cloned++;
          }
        }
      });
    }
  };
  return {
    run: function () {
      var css = postcss([plugin]).process(__input, { from: undefined }).css;
      return { css: css, stats: stats };
    },
    check: function (r) {
      var s = r.stats;
      return 'in=' + __input.length + ' out=' + r.css.length + ' rules=' + s.rules + ' decls=' + s.decls + ' atrules=' + s.atRules +
        ' comments=' + s.comments + ' cloned=' + s.cloned + ' hash=' + hash(r.css).toString(16);
    }
  };
})();
