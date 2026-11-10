// Method reads on objects with an internal slot (Map, Set, Date, RegExp,
// Error, wrappers): the read site's records, own shadowing and changes.
function show(label, value) { console.log(label + ': ' + JSON.stringify(value)); }
function size(c) { return c.has(1) + ':' + c.has(2); }
var m = new Map([[1, 'a']]), s = new Set([2]);
show('map and set', [size(m), size(s), size(m), size(s)]);
m.has = function () { return 'own'; };
show('own shadow', [size(m), size(new Map())]);
delete m.has;
show('own removed', size(m));
var originalHas = Map.prototype.has;
Map.prototype.has = function (k) { return 'patched ' + k; };
show('patched prototype', size(new Map()));
Map.prototype.has = originalHas;
class Counting extends Map { has(k) { return 'sub ' + originalHas.call(this, k); } }
show('subclass', [size(new Counting([[1, 1]])), size(m)]);
Object.setPrototypeOf(m, Set.prototype);
try { size(m); show('swapped prototype', 'no error'); } catch (e) { show('swapped prototype', e.constructor.name); }
function day(d) { return d.getUTCDate(); }
var d = new Date(Date.UTC(2020, 0, 15));
show('date', [day(d), day(d)]);
d.getUTCDate = function () { return 'own date'; };
show('date own', day(d));
function src(r) { return r.toString(); }
show('regexp', [src(/a/g), src(/b/)]);
function msg(e) { return e.toString(); }
show('error', [msg(new Error('x')), msg(new TypeError('y'))]);
function chars(o) { return o.charAt(0); }
show('string wrapper', [chars(new String('abc')), chars('xyz')]);
function fixed(n) { return n.toFixed(1); }
show('number wrapper', [fixed(new Number(2)), fixed(3)]);
var target = new Map([[1, 1]]);
var proxied = new Proxy(target, { get: function (t, k) { return k === 'has' ? function () { return 'trap'; } : t[k]; } });
show('proxy', size(proxied));
function first(u) { return u.at(0); }
show('typed array', [first(new Uint8Array([7])), first([8])]);
