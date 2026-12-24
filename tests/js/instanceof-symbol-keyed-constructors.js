// instanceof with constructors that have symbol keys: only an own or inherited
// @@hasInstance changes the result, and each step stays observable.
function show(label, value) { console.log(label + ': ' + JSON.stringify(value)); }
function attempt(f) { try { return f(); } catch (e) { return e.name; } }
var TypedArray = Object.getPrototypeOf(Int8Array);
var map = new Map(), bytes = new Int8Array(1);
function builtins() {
  return [map instanceof Map, map instanceof Set, map instanceof Promise, bytes instanceof Int8Array,
    bytes instanceof TypedArray, {} instanceof Int8Array, 1 instanceof Map, null instanceof Map, Object.create(null) instanceof Map];
}
show('builtins', builtins());

// Unrelated symbol keys, including an accessor that must not be read.
var other = Symbol('other'), reads = 0;
class Base { static [other] = 1; static get [Symbol.species]() { reads++; return Base; } }
class Child extends Base { static [other] = 2; }
var child = new Child();
function classes() { return [child instanceof Child, child instanceof Base, new Base() instanceof Child, {} instanceof Base]; }
show('classes', [classes(), reads]);

// The same call site sees a hook added to a parent, replaced and deleted.
var receivers = [];
Object.defineProperty(Base, Symbol.hasInstance, { configurable: true, writable: true, value: function (v) { receivers.push(this.name); return v === 1; } });
show('hook added', [classes(), 1 instanceof Child, receivers]);
Object.defineProperty(Base, Symbol.hasInstance, { value: function () { return 'truthy'; } });
show('hook replaced', classes());
delete Base[Symbol.hasInstance];
show('hook deleted', classes());

// A getter runs once per check; undefined and null mean the ordinary check.
var gets = 0, hook;
Object.defineProperty(Child, Symbol.hasInstance, { configurable: true, get: function () { gets++; return hook; } });
show('getter undefined', [child instanceof Child, {} instanceof Child, gets]);
hook = null; show('getter null', [child instanceof Child, gets]);
hook = 1; show('getter not callable', [attempt(function () { return 1 instanceof Child; }), gets]);
delete Child[Symbol.hasInstance];
show('getter deleted', [classes(), gets]);

// A hook on a built-in parent, and a changed constructor prototype.
Object.defineProperty(TypedArray, Symbol.hasInstance, { configurable: true, value: function (v) { return v === 1; } });
show('built-in hook', [1 instanceof Int8Array, bytes instanceof Int8Array, map instanceof Map]);
delete TypedArray[Symbol.hasInstance];
show('built-in hook deleted', builtins());
var hooked = function () {}; Object.defineProperty(hooked, Symbol.hasInstance, { value: function () { return true; } });
Object.setPrototypeOf(Child, hooked);
show('constructor prototype changed', [{} instanceof Child, {} instanceof Base]);
Object.setPrototypeOf(Child, Object.create(null));
show('no hook on the chain', [child instanceof Child, {} instanceof Child]);
Object.setPrototypeOf(Child, Base);

// Proxies: as the constructor, above it, and on the instance's chain.
var traps = [];
function traced(target) {
  return new Proxy(target, {
    get: function (t, k, r) { traps.push('get ' + String(k)); return Reflect.get(t, k, r); },
    getPrototypeOf: function (t) { traps.push('getPrototypeOf'); return Reflect.getPrototypeOf(t); }
  });
}
var ProxiedMap = traced(Map);
show('proxy constructor', [map instanceof ProxiedMap, traps]); traps = [];
class Above { static [other] = 1; }
Object.setPrototypeOf(Above, traced(function () {}));
show('proxy above', new Above() instanceof Above); traps = [];
show('proxy instance', [traced(map) instanceof Map, traps]); traps = [];

// `prototype` is still read each time.
function Swapped() {} Swapped[other] = 1;
var swapped = new Swapped(), results = [];
for (var i = 0; i < 4; i++) { if (i == 2) Swapped.prototype = {}; results.push(swapped instanceof Swapped); }
Swapped.prototype = 1;
show('prototype', [results, attempt(function () { return swapped instanceof Swapped; }), 1 instanceof Swapped]);
show('bound', [child instanceof Child.bind(null), map instanceof Child.bind(null)]);

// Right-hand sides that are not callable.
show('invalid', [1, 'x', null, undefined, Symbol.iterator, {}, { [other]: 1 }].map(function (C) { return attempt(function () { return map instanceof C; }); }));
show('object hook', 5 instanceof { [other]: 1, [Symbol.hasInstance]: function (v) { return v === 5; } });
