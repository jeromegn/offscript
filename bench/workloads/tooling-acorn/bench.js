// acorn parses a fixed real-world input (jQuery 3.7.1, held in __input) the way
// a linter or bundler does: locations, ranges, the token stream and comments.
var __bench = (function () {
  function mix(h, s) {
    for (var i = 0; i < s.length; i++) { h ^= s.charCodeAt(i); h = Math.imul(h, 0x01000193); }
    return h;
  }
  // Digest of the AST: node count, a hash of every node's type, start/end and
  // identifier/literal text, in traversal order. Computed in check(), untimed.
  function digestAst(root) {
    var h = 0x811c9dc5, nodes = 0, stack = [root];
    while (stack.length) {
      var node = stack.pop();
      if (Array.isArray(node)) {
        for (var i = node.length - 1; i >= 0; i--) {
          var item = node[i];
          if (item && typeof item === 'object') stack.push(item);
        }
        continue;
      }
      nodes++;
      h = mix(h, node.type); h = mix(h, String(node.start)); h = mix(h, String(node.end));
      if (node.type === 'Identifier') h = mix(h, node.name);
      else if (node.type === 'Literal') h = mix(h, node.raw);
      for (var key in node) {
        if (key === 'loc') continue;
        var value = node[key];
        if (value && typeof value === 'object' && (Array.isArray(value) || typeof value.type === 'string')) stack.push(value);
      }
    }
    return { nodes: nodes, hash: h >>> 0 };
  }
  return {
    run: function () {
      var tokens = [], comments = [];
      var ast = acorn.parse(__input, {
        ecmaVersion: 'latest', sourceType: 'script', locations: true, ranges: true,
        onToken: tokens, onComment: comments
      });
      return { ast: ast, tokens: tokens, comments: comments };
    },
    check: function (r) {
      var d = digestAst(r.ast);
      var th = 0x811c9dc5;
      for (var i = 0; i < r.tokens.length; i++) th = mix(th, r.tokens[i].type.label + ':' + r.tokens[i].start);
      return 'input=' + __input.length + ' nodes=' + d.nodes + ' tokens=' + r.tokens.length + ' comments=' + r.comments.length +
        ' ast=' + d.hash.toString(16) + ' tok=' + (th >>> 0).toString(16);
    }
  };
})();
