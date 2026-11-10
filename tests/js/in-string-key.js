// `key in object` with string keys held in variables, through plain chains
// and everything that must take the general path.
function show(label, value) { console.log(label + ': ' + JSON.stringify(value)); }
function has(keys, o) { return keys.map(function (k) { return k in o; }); }
var base = { line: 1, column: undefined };
var o = Object.create(base); o.source = 'x'; o['10'] = 1; o[3] = 2;
var keys = ['line', 'column', 'source', 'name', '10', '3', '4', 'toString', '__proto__', 'constructor', ''];
show('plain chain', has(keys, o));
show('computed names', has(['li' + 'ne', 'sou' + 'rce', 'na' + 'me', 'x'.repeat(80)], o));
var long = 'y'.repeat(70); o[long] = 1;
show('long key', [long in o, ('y'.repeat(70)) in o, ('y'.repeat(71)) in o]);
var bare = Object.create(null); bare.a = 1;
show('null prototype', has(['a', 'b', 'toString'], bare));
delete o.source; delete base.line;
show('after delete', has(['source', 'line', 'column'], o));
var dict = {}; for (var i = 0; i < 40; i++) dict['k' + i] = i; delete dict.k5;
show('dictionary', has(['k0', 'k5', 'k39', 'k40'], dict));
var getterBase = {}; Object.defineProperty(getterBase, 'g', { get: function () { throw new Error('no get'); } });
show('getter not run', has(['g', 'h'], Object.create(getterBase)));
var trapped = [];
var proxy = new Proxy({ p: 1 }, { has: function (t, k) { trapped.push(k); return k in t; } });
show('proxy on chain', [has(['p', 'q'], Object.create(proxy)), trapped]);
show('array', has(['0', '1', 'length', 'push', 'foo'], [5]));
show('string object', has(['0', 'length', 'x'], new String('a')));
class P { m() {} } class Q extends P { constructor() { super(); this.own = 1; } }
show('class instance', has(['own', 'm', 'constructor', 'n'], new Q()));
var sym = Symbol('s'); var withSym = {}; withSym[sym] = 1;
show('symbol', [sym in withSym, Symbol('s') in withSym]);
show('number key', [1 in { 1: 'a' }, 2 in { 1: 'a' }]);
try { 'a' in 'abc'; } catch (e) { show('primitive', e.constructor.name); }
var frozen = Object.freeze({ f: 1 });
show('frozen', has(['f', 'g'], frozen));
