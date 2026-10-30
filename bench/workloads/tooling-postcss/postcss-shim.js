// A minimal CommonJS environment for postcss's lib files: each file is wrapped
// as `var __pc_<name> = ...` in dependency order, and require() maps the
// relative names to those variables. The packages postcss pulls in for source
// maps, colours and ids are stubbed: this workload parses, transforms and
// prints CSS, with no `from`/`map` option.
var __pc_stubs = {
  'picocolors': (function () {
    var id = function (s) { return s; };
    var c = { isColorSupported: false, reset: id, bold: id, dim: id, italic: id, underline: id, inverse: id, hidden: id,
      strikethrough: id, black: id, red: id, green: id, yellow: id, blue: id, magenta: id, cyan: id, white: id, gray: id };
    c.createColors = function () { return c; };
    return c;
  })(),
  'nanoid/non-secure': { nanoid: function (n) { return 'x'.repeat(n || 21); } },
  'source-map-js': { SourceMapConsumer: function () {}, SourceMapGenerator: function () {} },
  'path': {
    sep: '/',
    dirname: function (p) { var i = p.lastIndexOf('/'); return i < 0 ? '.' : p.slice(0, i) || '/'; },
    isAbsolute: function (p) { return p.charAt(0) === '/'; },
    resolve: function () { return Array.prototype.join.call(arguments, '/'); },
    join: function () { return Array.prototype.join.call(arguments, '/'); },
    relative: function (a, b) { return b; }
  },
  'url': { fileURLToPath: function (u) { return String(u); }, pathToFileURL: function (p) { return { href: 'file://' + p }; } },
  'fs': { existsSync: function () { return false; }, readFileSync: function () { return ''; }, realpathSync: function (p) { return p; } }
};
function require(name) {
  switch (name) {
    case './tokenize': return __pc_tokenize;
    case './terminal-highlight': return __pc_terminal_highlight;
    case './css-syntax-error': return __pc_css_syntax_error;
    case './stringifier': return __pc_stringifier;
    case './stringify': return __pc_stringify;
    case './symbols': return __pc_symbols;
    case './node': return __pc_node;
    case './comment': return __pc_comment;
    case './declaration': return __pc_declaration;
    case './container': return __pc_container;
    case './at-rule': return __pc_at_rule;
    case './document': return __pc_document;
    case './previous-map': return __pc_previous_map;
    case './input': return __pc_input;
    case './root': return __pc_root;
    case './list': return __pc_list;
    case './rule': return __pc_rule;
    case './fromJSON': return __pc_fromJSON;
    case './map-generator': return __pc_map_generator;
    case './parser': return __pc_parser;
    case './parse': return __pc_parse;
    case './warning': return __pc_warning;
    case './result': return __pc_result;
    case './warn-once': return __pc_warn_once;
    case './lazy-result': return __pc_lazy_result;
    case './no-work-result': return __pc_no_work_result;
    case './processor': return __pc_processor;
    case './result.js': return __pc_result;
    default:
      if (__pc_stubs[name]) return __pc_stubs[name];
      throw new Error('postcss shim: cannot require ' + name);
  }
}
