// ts.transpileModule: the TypeScript compiler's syntactic pipeline (scanner,
// parser, the ES2015 and CommonJS transformers, emitter) on a fixed real-world
// input (TypeScript's own src/compiler/watch.ts, held in __input). No type
// checking, no lib files, no host. Only the first call pays the compiler's
// lazy initialisation, so later iterations are cheaper.
var __bench = (function () {
  function hash(s) {
    var h = 0x811c9dc5;
    for (var i = 0; i < s.length; i++) { h ^= s.charCodeAt(i); h = Math.imul(h, 0x01000193); }
    return h >>> 0;
  }
  return {
    run: function () {
      var out = ts.transpileModule(__input, {
        fileName: 'watch.ts',
        reportDiagnostics: true,
        compilerOptions: {
          target: ts.ScriptTarget.ES2015, module: ts.ModuleKind.CommonJS,
          newLine: ts.NewLineKind.LineFeed, noEmitHelpers: false, sourceMap: false
        }
      });
      return out;
    },
    check: function (out) {
      var text = out.outputText;
      return 'in=' + __input.length + ' out=' + text.length + ' diagnostics=' + (out.diagnostics ? out.diagnostics.length : 0) +
        ' hash=' + hash(text).toString(16) + ' ts=' + ts.version;
    }
  };
})();
