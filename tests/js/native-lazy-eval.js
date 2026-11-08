function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + actual + ' !== ' + expected);
}
var indirect = globalThis.eval;
let dynamicLexical = 9;
if (typeof indirect === 'function') {
  var dynamicGlobal = 4;
  var fn = indirect('(function globalRead(x) { return dynamicGlobal + dynamicLexical + x; })');
  check(fn(2), 15, 'global captures');
  dynamicGlobal = 8; dynamicLexical = 11;
  check(fn(2), 21, 'global mutation');
  var create = indirect("(function create(seed) {\n    let value = seed;\n    return eval('({ read: function read() { return value; }, add: function add(n) { value += n; return value; }, arrow: () => value })');\n  })");
  var a = create(10), b = create(20);
  check(a.add(3), 13, 'direct eval write');
  check(b.read(), 20, 'separate eval environments');
  check(a.arrow(), 13, 'direct eval arrow');
  var inner = indirect('(function () { var local = 7; return function child(n) { local += n; return local; }; })()');
  check(inner(2), 9, 'eager IIFE capture');
  check(inner(3), 12, 'eager IIFE mutation');
  var declared = indirect("(function declared() {\n    eval('var localBox = 40; function evalDeclaration() { return ++localBox; }');\n    return evalDeclaration;\n  })");
  check(declared()(), 41, 'eval declarations');
  var shadowed = indirect("(function shadowed() { var undefined = 23; return eval('(function () { return undefined; })'); })");
  check(shadowed()(), 23, 'shadowed undefined');
  var temporal = indirect("(function temporal() { var f = eval('(function () { return later; })'); let later = 25; return f; })");
  check(temporal()(), 25, 'outer lexical initialization');
  check(a.read.name, 'read', 'name'); check(a.add.length, 1, 'length');
  check(a.read.toString(), 'function read() { return value; }', 'source');
  var strict = indirect('(function strictFactory() { "use strict"; return function () { return this; }; })')();
  check(strict(), undefined, 'inherited strictness');
  var lexical = indirect("(function lexical() { return eval('() => this.value + arguments[0]'); })");
  check(lexical.call({value: 7}, 8)(), 15, 'lexical this and arguments');
  var target = indirect("(function target() { return eval('() => new.target'); })");
  check(new target()(), target, 'lexical new.target fallback');
  var withRead = indirect("(function () { with ({dynamicGlobal: 31}) { return eval('(function () { return dynamicGlobal; })'); } })")();
  check(withRead(), 31, 'with fallback');
  var direct = indirect('(function () { var local = 5; return eval("local + 1"); })');
  check(direct(), 6, 'direct eval body fallback');
  var obj = indirect('({ get value() { return dynamicGlobal; }, set value(x) { dynamicGlobal = x; }, method(x) { return this.value + x; } })');
  obj.value = 12; check(obj.method(4), 16, 'method and accessors');
  var Class = indirect('(class Private { #n = 27; read() { return this.#n; } })');
  check(new Class().read(), 27, 'class fallback');
  var maker = new Function('x', 'return function inner(y) { return x + y + dynamicGlobal; };');
  check(maker(3)(4), 19, 'Function constructor closure');
  check(maker.name, 'anonymous', 'Function name'); check(maker.length, 1, 'Function length');
  check(new Function('a', 'return a + 2').toString(), 'function anonymous(a\n) {\nreturn a + 2\n}', 'Function source fallback');
  check(new Function('return typeof anonymous')(), 'undefined', 'Function self binding fallback');
  var ctor = new Function('x', 'this.x = x;'); check(new ctor(33).x, 33, 'construct');
  var source = '({ foo(x) { return x + 1; }, bar: x => x * 2 })';
  var p = indirect(source), q = indirect(source);
  check(p.foo(4), 5, 'method first'); check(q.bar(5), 10, 'arrow second');
  check(p.foo === q.foo, false, 'fresh identity');
  var key = 'dynamic_'.repeat(12), keyed = {};
  var keyedRead = indirect('/* \u{1f642} */ (function (o) { return o.' + key + '; })');
  keyed[key] = 37;
  check(keyedRead(keyed), 37, 'map-local key before first call');
  keyed[key] = 38;
  check(keyedRead(keyed), 38, 'canonical key alias after first call');
  check(Object.keys(keyed).join(), key, 'canonical key ordering');
  check(keyedRead.toString(), 'function (o) { return o.' + key + '; }', 'Unicode source position');
  var factorial = indirect('(function factorial(n) { return n ? n * factorial(n - 1) : 1; })');
  check(factorial(5), 120, 'named expression recursion');
  indirect('function lazyRebound() { return lazyRebound; }');
  var savedDecl = lazyRebound; lazyRebound = 23;
  check(savedDecl(), 23, 'mutable global declaration');
  var reboundFactory = indirect('(function () { eval("function localRebound() { return localRebound; }"); var saved = localRebound; localRebound = 31; return saved; })');
  check(reboundFactory()(), 31, 'mutable eval declaration');
  var self = indirect('(function localSelf() { return localSelf; })');
  globalThis.localSelf = 47;
  check(self(), self, 'named expression self binding');
  var dynamicMarker = {}, throwing = indirect('(function () { throw dynamicMarker; })');
  for (var attempt = 0; attempt < 2; attempt++) {
    try { throwing(); throw new Error('missing deferred throw'); }
    catch (error) { check(error, dynamicMarker, 'deferred exception identity'); }
  }
  var template = indirect('(function tagSite(tag) { return tag`same`; })');
  var first; function tag(strings) { if (!first) first = strings; return strings === first; }
  check(template(tag), true, 'template first'); check(template(tag), true, 'template repeat');
  for (var i = 0; i < 270; i++) indirect('(function orphan' + i + '() { return ' + i + '; })');
  check(inner(1), 13, 'live closure after namespace release');
  check(a.read(), 13, 'live caller capture after release');
  check(a.read.toString(), 'function read() { return value; }', 'live source after release');
}
print('native lazy eval ok');
