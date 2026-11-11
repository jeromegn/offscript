// RegExp objects validate their pattern and flags when created and compile
// on first use. Errors stay at creation; every use path compiles.
function t(label, f) {
  try { var v = f(); console.log(label + ': ' + (typeof v === 'object' && v !== null ? JSON.stringify(v) : String(v))); }
  catch (e) { console.log(label + ': ' + e.name); }
}
// Construction-time errors in every form.
t('ctor bad pattern', function () { return new RegExp('a('); });
t('ctor bad class', function () { return new RegExp('[b-a]'); });
t('ctor bad flags', function () { return new RegExp('a', 'gg'); });
t('ctor unknown flag', function () { return new RegExp('a', 'x'); });
t('ctor u and v', function () { return new RegExp('a', 'uv'); });
t('ctor bad unicode escape', function () { return new RegExp('\\u{110000}', 'u'); });
t('ctor bad named group', function () { return new RegExp('(?<a>x)(?<a>y)'); });
t('call bad pattern', function () { return RegExp('*'); });
t('from regexp bad flags', function () { return RegExp(/a/, 'q'); });
t('from regexp ok', function () { return RegExp(/a(b)/g, 'i').exec('xAB'); });
t('compile bad', function () { var r = /a/; r.compile('('); return r.source; });
t('compile ok', function () { var r = /a/; r.compile('b+', 'g'); return r.source + ' ' + r.flags + ' ' + r.test('abbb') + ' ' + r.lastIndex; });
t('eval literal bad', function () { return eval('/a(/'); });
t('Function literal bad', function () { return Function('return /[/')(); });
t('error message stable', function () { try { new RegExp('a('); } catch (e) { return e instanceof SyntaxError && e.message.length > 0; } });
// Reads that need no program.
var r = new RegExp('(?<word>\\w+)-(\\d+)', 'dgimsy');
t('source', function () { return r.source; });
t('flags', function () { return r.flags; });
t('flag getters', function () { return [r.global, r.ignoreCase, r.multiline, r.dotAll, r.unicode, r.unicodeSets, r.sticky, r.hasIndices].join(); });
t('lastIndex', function () { r.lastIndex = 3; return r.lastIndex; });
t('toString', function () { return String(r) + ' ' + RegExp.prototype.toString.call(r); });
t('never used', function () { var unused = new RegExp('[\\u0591-\\u06ef]+(?=x)', 'u'); return typeof unused; });
// First use through each method.
function fresh() { return new RegExp('(?<word>[a-z]+)(\\d)', 'g'); }
t('exec', function () { var x = fresh().exec('ab1 cd2'); return [x[0], x[1], x[2], x.index, x.groups.word]; });
t('test', function () { return fresh().test('zz9'); });
t('match', function () { return 'ab1 cd2'.match(fresh()); });
t('matchAll', function () { return Array.from('ab1 cd2'.matchAll(fresh()), function (m) { return m.groups.word; }); });
t('replace string', function () { return 'ab1 cd2'.replace(fresh(), '$<word>[$2]'); });
t('replace fn', function () { return 'ab1 cd2'.replace(fresh(), function (m, w, d, i, s, g) { return g.word + d; }); });
t('replaceAll', function () { return 'ab1 cd2'.replaceAll(fresh(), '<$1>'); });
t('search', function () { return 'xx ab1'.search(new RegExp('[a-z]+\\d')); });
t('split', function () { return 'a1b2c'.split(new RegExp('(\\d)')); });
t('sticky', function () { var s = new RegExp('a', 'y'); s.lastIndex = 1; return [s.test('ba'), s.lastIndex]; });
t('indices', function () { return new RegExp('(?<w>b)', 'd').exec('abc').indices.groups.w; });
t('symbol replace', function () { return RegExp.prototype[Symbol.replace].call(new RegExp('o', 'g'), 'foo', '0'); });
t('symbol split limit', function () { return RegExp.prototype[Symbol.split].call(new RegExp(','), 'a,b,c', 2); });
t('literal in loop', function () { var n = 0; for (var i = 0; i < 50; i++) if (/x(\d)/.exec('ax' + (i % 10))[1] === '3') n++; return n; });
t('ctor in loop', function () { var n = 0; for (var i = 0; i < 50; i++) if (new RegExp('y(\\d)').exec('by' + (i % 10))[1] === '4') n++; return n; });
// Subclasses and overridden methods.
class R extends RegExp { exec(s) { var m = super.exec(s); if (m) m.sub = true; return m; } }
t('subclass exec', function () { var m = new R('q(\\d)').exec('q7'); return [m[1], m.sub]; });
t('subclass test', function () { return new R('q').test('xq'); });
t('subclass match', function () { return 'q1 q2'.match(new R('q\\d', 'g')); });
t('subclass bad', function () { return new R('('); });
var custom = new RegExp('a');
custom.exec = function () { return { 0: 'fake', length: 1, index: 0 }; };
t('own exec override', function () { return custom.test('zzz') + ' ' + 'zzz'.replace(custom, 'X'); });
var sym = new RegExp('b');
sym[Symbol.match] = function () { return ['overridden']; };
t('symbol match override', function () { return 'abc'.match(sym); });
t('species', function () { class S extends RegExp { static get [Symbol.species]() { return RegExp; } } return 'a-b'.split(new S('-')); });
