// @babel/parser parses a fixed real-world input (jQuery 3.7.1, held in
// __input) with ranges and the token stream, as a transform pipeline would.
var __bench = (function () {
  function mix(h, s) {
    for (var i = 0; i < s.length; i++) { h ^= s.charCodeAt(i); h = Math.imul(h, 0x01000193); }
    return h;
  }
  // Digest of the AST: node count and a hash of every node's type, start/end
  // and identifier/literal text, in traversal order. Computed in check(), untimed.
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
      else if (node.extra && typeof node.extra.raw === 'string') h = mix(h, node.extra.raw);
      for (var key in node) {
        if (key === 'loc' || key === 'tokens' || key === 'extra') continue;
        var value = node[key];
        if (value && typeof value === 'object' && (Array.isArray(value) || typeof value.type === 'string')) stack.push(value);
      }
    }
    return { nodes: nodes, hash: h >>> 0 };
  }
  return {
    run: function () {
      return babelParser.parse(__input, { sourceType: 'script', ranges: true, tokens: true });
    },
    check: function (ast) {
      var d = digestAst(ast.program);
      var th = 0x811c9dc5, tokens = ast.tokens;
      for (var i = 0; i < tokens.length; i++) {
        var t = tokens[i];
        th = mix(th, (typeof t.type === 'string' ? t.type : t.type.label) + ':' + t.start);
      }
      return 'input=' + __input.length + ' nodes=' + d.nodes + ' tokens=' + tokens.length + ' comments=' + ast.comments.length +
        ' ast=' + d.hash.toString(16) + ' tok=' + (th >>> 0).toString(16);
    }
  };
})();
