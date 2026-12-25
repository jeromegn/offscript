// A returned method call takes the built-in's call-site intrinsic, after the
// guard that lets a strict function call itself without growing the stack.
'use strict';
const map = new Map([['a', 1], ['z', undefined]]);
const cache = {
    get(key) { return map.get(key); },
    has(key) { return map.has(key); },
    either(key) { return map.has(key) ? map.get(key) : cache.has(key) || map.delete(key); },
};
function cut(text, from) { return text.slice(from); }
function code(text, at) { return text.charCodeAt(at); }
function floor(value) { return Math.floor(value); }
function isList(value) { return Array.isArray(value); }
function matches(pattern, text) { return pattern.test(text); }
function add(list, value) { return list.push(value); }
function run() {
    const list = [];
    return [cache.get('a'), cache.get('b'), cache.has('z'), cache.either('z'), cache.either('b'), cut('hello', 2),
        cut([1, 2, 3], 1), code('A', 0), code('A', 4), floor(-1.5), isList([]), isList({}),
        matches(/^[a-z]+$/, 'abc'), matches(/^[a-z]+$/, 'a1'), add(list, 4), list.length].map(String).join('|');
}
let last;
for (let i = 0; i < 3000; i++) last = run();
console.log(last);

// The callee can be the running function under the built-in's name.
const own = { get: function get(n) { return n === 0 ? this === own : own.get(n - 1); } };
console.log(own.get(100000));

// Replaced, inherited and foreign callees, and receivers of another kind.
const real = Map.prototype.get;
Map.prototype.get = function (key) { return 'replaced ' + key + ' ' + arguments.length; };
console.log(cache.get('a'));
Map.prototype.get = real;
map.get = key => 'own ' + key;
console.log(cache.get('a'));
delete map.get;
console.log(cache.get('a'));
function read(target, key) { return target.get(key); }
const seen = [];
for (const target of [map, new WeakMap(), { get: k => k + '!' }, { __proto__: Map.prototype }, null]) {
    try { seen.push(String(read(target, 'a'))); } catch (error) { seen.push(error.constructor.name); }
}
console.log(seen.join());

// The callee is read before the argument is evaluated.
const order = [];
const target = { get get() { order.push('callee'); return real; } };
function ordered() { return target.get((order.push('argument'), 'a')); }
try { ordered(); } catch (error) { order.push(error.constructor.name); }
console.log(order.join());

// A returned call inside try still reaches its handler.
function guarded(value) { try { return value.get('a'); } catch { return 'caught'; } finally { seen.length = 0; } }
console.log(guarded({}), guarded(map), seen.length);

// Mutual calls with built-in names must preserve the receiver and call
// depth. The fallback must unwind completely after a stack overflow.
const left = {
    get(n) { return n === 0 ? this : right.has(n - 1); },
    min(n) { return n === 0 ? 41 : right.charCodeAt(n - 1); },
};
const right = {
    has(n) { return n === 0 ? this : left.get(n - 1); },
    charCodeAt(n) { return n === 0 ? 42 : left.min(n - 1); },
};
if (left.get(55) !== right || left.min(55) + 1 !== 43) throw Error('mutual call');
let overflow = false;
try { left.get(1000000); } catch (e) { overflow = e instanceof RangeError; }
if (!overflow || right.has(25) !== left) throw Error('call depth');
function relay(f, a, b) { return f.call(this, a, b); }
function combine(a, b) { return this === right ? a - b : -1; }
if (relay.call(right, combine, 52, 10) !== 42) throw Error('call receiver');
