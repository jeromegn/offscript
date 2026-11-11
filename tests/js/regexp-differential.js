// A differential test of the RegExp engine: a fixed-seed generator of
// patterns, flags and subjects, run through exec (with lastIndex), test,
// match, matchAll, replace, split and search. The expected output is node's
// (v26); each line hashes a block of cases, so a mismatch names its block.
// Set VERBOSE to print every case instead (to diff against node).
var VERBOSE = false;
var SEED = 20261110;
var PATTERNS = 1600;

var state = SEED >>> 0;
function rand() {
  // xorshift32
  state ^= state << 13; state >>>= 0;
  state ^= state >>> 17;
  state ^= state << 5; state >>>= 0;
  return state / 4294967296;
}
function pick(list) { return list[Math.floor(rand() * list.length)]; }
function chance(p) { return rand() < p; }
function int(lo, hi) { return lo + Math.floor(rand() * (hi - lo + 1)); }

// Known divergences from node are left out so that the test passes
// (docs/regexp-engine.md): U+017F and U+212A, `\-` outside a class with u
// or v, \P{...} with v and i, and surrogate pairs with v (node advances
// lastIndex by code units there).
var CHARS = ['a', 'b', 'c', 'a', 'b', 'x', '-', ' ', '.', '\n', 'A', 'B', '1', '2', 'é', 'É', 'K', 'k', 's', 'S', '"', '\\', '𝒳', '😀', '\ud800', '\udc00', '_'];
var ESC = { '-': '\\-', '.': '\\.', '\n': '\\n', '"': '"', '\\': '\\\\', ' ': ' ' };
function litChar(c, unicode) { return c === '-' && unicode ? '-' : ESC[c] !== undefined ? ESC[c] : c; }

// Pattern generation: returns { src, nested } where nested says the piece
// contains a quantifier (to bound subject lengths for nested quantifiers).
function Gen(flags) {
  this.unicode = flags.indexOf('u') >= 0 || flags.indexOf('v') >= 0;
  this.sets = flags.indexOf('v') >= 0;
  this.groups = 0;
  this.names = [];
  this.nested = false;
}
Gen.prototype.cls = function () {
  var items = [], n = int(1, 3), i;
  for (i = 0; i < n; i++) {
    var r = rand();
    if (r < 0.15) items.push(pick(['\\d', '\\w', '\\s', '\\D', '\\W']));
    else if (r < 0.3) items.push(pick(['a-c', 'A-Z', '0-9', 'a-z']));
    else if (r < 0.35 && this.unicode) items.push(pick(['\\p{L}', '\\p{Lu}', this.sets ? '\\p{Ll}' : '\\P{L}', '\\p{Script=Latin}']));
    else {
      var c = pick(CHARS);
      if (!this.unicode && c.length === 2) c = c[0];
      if (this.unicode && (c === '\ud800' || c === '\udc00')) c = 'b';
      items.push(c === '-' ? '\\-' : c === '\\' ? '\\\\' : c === ']' ? '\\]' : c === '\n' ? '\\n' : (this.sets && '()[]{}/|&!#$%*+,.:;<=>?@^`~'.indexOf(c) >= 0) ? '\\' + c : c);
    }
  }
  var body = items.join('');
  if (this.sets && chance(0.25)) {
    var op = pick(['--', '&&']);
    body = '[' + body + ']' + op + '[' + pick(['\\d', 'a-b', '\\s', 'x']) + ']';
    if (chance(0.3)) body += '\\q{ab|c}';
  }
  return '[' + (chance(0.25) ? '^' : '') + body + ']';
};
Gen.prototype.atom = function (depth) {
  var r = rand();
  if (r < 0.32) {
    var c = pick(CHARS);
    if (!this.unicode && c.length === 2 && chance(0.5)) c = c[0];
    if (this.sets && '()[]{}/|'.indexOf(c) >= 0) c = 'a';
    return litChar(c, this.unicode);
  }
  if (r < 0.42) return this.cls();
  if (r < 0.52) return pick(['\\d', '\\w', '\\s', '\\W', '.', '\\S']);
  if (r < 0.56) return pick(['^', '$', '\\b', '\\B']);
  if (r < 0.58 && this.groups > 0) return '\\' + int(1, this.groups);
  if (r < 0.59 && this.names.length) return '\\k<' + pick(this.names) + '>';
  if (r < 0.62 && this.unicode) return pick(['\\p{L}', '\\p{N}', this.sets ? '\\p{Lu}' : '\\P{Ll}', '\\p{Emoji_Presentation}']);
  if (depth > 2) return pick(['a', 'b', 'c']);
  if (r < 0.80) {
    var kind = rand(), inner = this.alt(depth + 1);
    if (kind < 0.45) { this.groups++; return '(' + inner + ')'; }
    if (kind < 0.6) {
      this.groups++;
      var name = 'n' + this.names.length;
      this.names.push(name);
      return '(?<' + name + '>' + inner + ')';
    }
    if (kind < 0.67) return '(?' + pick(['i', 'm', 's', '-i']) + ':' + inner + ')';
    return '(?:' + inner + ')';
  }
  if (r < 0.9) return '(?' + pick(['=', '!', '<=', '<!']) + this.alt(depth + 1) + ')';
  return pick(['a', 'b', 'x']);
};
Gen.prototype.piece = function (depth) {
  var before = this.nested;
  var a = this.atom(depth);
  if (/^(\^|\$|\\b|\\B)$/.test(a) || a.indexOf('(?=') === 0 || a.indexOf('(?!') === 0 || a.indexOf('(?<=') === 0 || a.indexOf('(?<!') === 0) {
    if (this.unicode || a.indexOf('(?<') === 0 || /^(\^|\$|\\b|\\B)$/.test(a)) return a;
  }
  if (chance(0.35)) {
    var q = pick(['*', '+', '?', '{2}', '{1,3}', '{0,2}', '{2,}']);
    if (chance(0.3)) q += '?';
    if (a.length > 2 && a[0] === '(') this.nested = true;
    return a + q;
  }
  this.nested = before || this.nested;
  return a;
};
Gen.prototype.seq = function (depth) {
  var n = int(1, depth === 0 ? 5 : 3), out = '';
  for (var i = 0; i < n; i++) out += this.piece(depth);
  return out;
};
Gen.prototype.alt = function (depth) {
  var out = this.seq(depth);
  while (chance(depth === 0 ? 0.3 : 0.2)) out += '|' + this.seq(depth);
  return out;
};

var FLAGS = ['', '', 'g', 'g', 'i', 'gi', 'm', 'gm', 's', 'y', 'gy', 'u', 'gu', 'iu', 'v', 'gv', 'iv', 'yu', 'ms', 'gimsu', 'd', 'dg'];

function subject(len, sets) {
  var s = '';
  for (var i = 0; i < len; i++) {
    var c = pick(CHARS);
    s += sets && c.length === 2 ? 'x' : c;
  }
  return s;
}

function show(v) {
  if (v === null) return 'null';
  if (v === undefined) return 'u';
  if (typeof v === 'string') return JSON.stringify(v);
  if (Array.isArray(v)) {
    var parts = [];
    for (var i = 0; i < v.length; i++) parts.push(show(v[i]));
    var extra = '';
    if ('index' in v) extra += '@' + v.index;
    if (v.groups) {
      var keys = Object.keys(v.groups).sort();
      extra += '{' + keys.map(function (k) { return k + ':' + show(v.groups[k]); }).join(',') + '}';
    }
    if (v.indices) {
      extra += '<' + v.indices.map(function (p) { return p ? p[0] + '-' + p[1] : 'u'; }).join(',') + '>';
    }
    return '[' + parts.join(',') + ']' + extra;
  }
  return String(v);
}

function runCase(src, flags, s) {
  var out = [];
  // Drawn first, so that a pattern one engine rejects does not shift the
  // random stream.
  var extra = int(0, s.length + 1);
  var re;
  try { re = new RegExp(src, flags); } catch (e) { return 'E:' + e.name; }
  var global = flags.indexOf('g') >= 0, sticky = flags.indexOf('y') >= 0;
  // exec with lastIndex, from a few starts.
  var starts = global || sticky ? [0, extra] : [0];
  for (var k = 0; k < starts.length; k++) {
    re.lastIndex = starts[k];
    var steps = 0, m;
    while (steps++ < 40) {
      m = re.exec(s);
      out.push(show(m) + ':' + re.lastIndex);
      if (!m || !(global || sticky)) break;
      if (m[0] === '') re.lastIndex++;
    }
  }
  re.lastIndex = 0;
  out.push('t' + re.test(s) + re.lastIndex);
  re.lastIndex = 0;
  out.push('m' + show(s.match(re)));
  if (global) {
    var all = [];
    for (var it of s.matchAll(re)) all.push(show(it));
    out.push('A' + all.join(';'));
  }
  re.lastIndex = 0;
  out.push('r' + s.replace(re, '<$&|$1|$`>'));
  re.lastIndex = 0;
  out.push('f' + s.replace(re, function () {
    var a = [];
    for (var i = 0; i < arguments.length; i++) a.push(typeof arguments[i] === 'object' ? show(Object.keys(arguments[i]).sort()) : show(arguments[i]));
    return '(' + a.join(',') + ')';
  }));
  re.lastIndex = 0;
  out.push('s' + show(s.split(re)));
  out.push('S' + s.search(re) + ':' + re.lastIndex);
  return out.join(' ');
}

function hash(h, str) {
  for (var i = 0; i < str.length; i++) h = Math.imul(h ^ str.charCodeAt(i), 16777619) >>> 0;
  return h;
}

var print = typeof console !== 'undefined' ? function (x) { console.log(x); } : globalThis.print;
var block = 0, h = 2166136261, cases = 0, errors = 0, matched = 0;
for (var p = 0; p < PATTERNS; p++) {
  var flags = pick(FLAGS);
  var g = new Gen(flags);
  var src = g.alt(0);
  var subjects = int(2, 3);
  for (var j = 0; j < subjects; j++) {
    var len = g.nested ? int(0, 10) : chance(0.1) ? int(30, 120) : int(0, 16);
    var s = subject(len, flags.indexOf('v') >= 0);
    var result = runCase(src, flags, s);
    cases++;
    if (result.indexOf('E:') === 0) errors++;
    else if (result.indexOf('null') !== 0) matched++;
    if (VERBOSE) print(p + ' ' + JSON.stringify(src) + ' ' + flags + ' ' + JSON.stringify(s) + ' => ' + JSON.stringify(result));
    h = hash(h, result);
  }
  if ((p + 1) % 100 === 0) {
    if (!VERBOSE) print('patterns ' + (p - 99) + '-' + p + ': ' + h.toString(16));
    h = 2166136261;
  }
}
// Nested quantifiers over bodies that can match empty, the shape of the
// pattern that backtracked without end (03d7b916): (?:(?:X)q1)q2 and
// three-level variants, with captures, alternation and a tail.
var BODIES = ['a*', 'a?', '(a*)', '(a|)', 'a+?', '(?:a|b)*', '\\w*', '.*?', '(a*)+', '(?:)', '(b?a?)', 'a{0,2}', '(?:a|(b))*?'];
var QUANTS = ['*', '+', '?', '{0,2}', '{2}', '{1,3}', '{2,}', '*?', '+?', '{2}?', '{0,3}?'];
var BOUNDED = ['?', '{0,2}', '{2}', '{1,2}', '??'];
var TAILS = ['x', '$', 'b', '(?=a)', '', 'a', '(?!b)c?', '\\1'];
var NESTED = 1500;
for (var k = 0; k < NESTED; k++) {
  var inner = '(?:' + pick(BODIES) + ')' + pick(QUANTS);
  var deep = chance(0.5);
  if (deep) inner = pick(['(?:', '(']) + inner + (chance(0.3) ? '|' + pick(BODIES) : '') + ')' + pick(QUANTS);
  // Three unbounded levels are exponential in every backtracking engine.
  var nsrc = (chance(0.2) ? '^' : '') + '(?:' + inner + ')' + (deep ? pick(BOUNDED) : pick(QUANTS)) + pick(TAILS);
  var nflags = pick(['', 'g', 'y', 'gu', 'i', 'gm']);
  for (var j2 = 0; j2 < 2; j2++) {
    var ns = '';
    var nlen = int(0, 6);
    for (var c2 = 0; c2 < nlen; c2++) ns += pick(['a', 'a', 'b', 'x', 'c']);
    var nres = runCase(nsrc, nflags, ns);
    cases++;
    if (VERBOSE) print('nested ' + k + ' ' + JSON.stringify(nsrc) + ' ' + nflags + ' ' + JSON.stringify(ns) + ' => ' + JSON.stringify(nres));
    h = hash(h, nres);
  }
  if ((k + 1) % 500 === 0) {
    if (!VERBOSE) print('nested ' + (k - 499) + '-' + k + ': ' + h.toString(16));
    h = 2166136261;
  }
}

// Fixed cases: nested counted loops over a nullable body backtracked
// forever, growing the backtrack stack until the engine's memory ran out
// (an abort that ended the program) before the loop's entry was restored.
var FIXED = [
  ['(?:(?:a*){2}){2}x', '', 'a'], ['(?:(a*){0,2}){0,2}x', '', 'aaa'], ['(?:(.*){0,2}){0,2}\\s', 'd', 'xB\ud800bb'],
  ['(?:(a*)+){2}b', '', 'aab'], ['(?:(a|)*){3}$', '', 'aa'], ['(?:(?:a*){2}){2}', 'g', 'aaba'],
  ['(^|[^\\\\])"\\\\/Date\\((-?[0-9]+)\\)\\\\/"', 'g', 'x"\\/Date(12)\\/" "\\/Date(-3)\\/"'],
  ['(\\w+)@([\\w.]+\\.\\w+)', 'g', 'mail to user1@ex.com or a@b.c now'], ['\\s{2,}', 'g', 'a  b c   d'],
  ['(?<y>\\d{4})-(?<m>\\d\\d)', 'g', 'on 2024-05 and 1999-12-31'], ['^\\s*|\\s*$', 'g', '  ab  '],
];
for (var q = 0; q < FIXED.length; q++) {
  var fixed = runCase(FIXED[q][0], FIXED[q][1], FIXED[q][2]);
  cases++;
  if (VERBOSE) print('fixed ' + q + ' => ' + JSON.stringify(fixed));
  h = hash(h, fixed);
}
if (!VERBOSE) print('fixed cases: ' + h.toString(16));
print('cases ' + cases + ', syntax errors ' + errors + ', first exec matched ' + matched);
