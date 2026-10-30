// app-objects: what object-heavy page code does to the engine's object model.
// Literals of many different shapes feeding polymorphic readers, dictionaries
// built with dynamic keys and delete, pre-class prototype chains, deep
// clone/merge/equal over JSON-like trees, accessors installed with
// defineProperty. (The Proxy-based reactive store lives in app-proxy.)
var __bench = (function () {
  function makeRng(seed) {
    var s = seed >>> 0;
    return function () { s = (Math.imul(s, 1664525) + 1013904223) >>> 0; return s / 4294967296; };
  }
  function mix(h, x) { return Math.imul(h ^ (x | 0), 16777619) >>> 0; }
  function hashString(h, str) {
    for (var i = 0; i < str.length; i++) h = mix(h, str.charCodeAt(i));
    return h;
  }
  var hasOwn = Object.prototype.hasOwnProperty;

  // ---- 1. many literal shapes
  function makeEvent(i) {
    switch (i % 12) {
      case 0: return { id: i, type: 'click', x: i % 100, y: i % 50 };
      case 1: return { type: 'key', id: i, code: 65 + i % 26, shift: i % 2 === 0 };
      case 2: return { id: i, type: 'scroll', dx: 0, dy: i % 10, target: { id: 'a' + i } };
      case 3: return { id: i, type: 'resize', w: 800 + i % 5, h: 600, extra: null };
      case 4: return { type: 'load', id: i, url: '/u/' + i, status: 200 };
      case 5: return { id: i, type: 'click', x: i, y: i, button: 0, ctrl: false };
      case 6: return { meta: { n: i }, id: i, type: 'custom', detail: [i] };
      case 7: return { id: i, type: 'key', code: 13, key: 'Enter' };
      case 8: return { id: i, type: 'input', value: 'v' + i, composing: false, data: null };
      case 9: return { type: 'focus', id: i };
      case 10: return { id: i, type: 'error', message: 'e' + i, stack: undefined, code: i % 7 };
      default: return { id: i, type: 'tick', t: i * 16, dt: 16, frame: i >> 4 };
    }
  }
  function describeEvent(e) {
    var s = e.id + e.type;
    if (e.x !== undefined) s += e.x + e.y;
    if (e.code) s += e.code;
    if (e.message) s += e.message.length;
    if (e.target) s += e.target.id;
    return s.length;
  }

  // ---- 3. prototype chains (pre-class style)
  function Animal(name) { this.name = name; this.energy = 10; }
  Animal.prototype.speak = function () { return this.name + ' makes a sound'; };
  Animal.prototype.eat = function (n) { this.energy += n; return this; };
  Animal.prototype.kind = 'animal';
  function Dog(name) { Animal.call(this, name); this.tricks = []; }
  Dog.prototype = Object.create(Animal.prototype, { constructor: { value: Dog, writable: true, configurable: true } });
  Dog.prototype.speak = function () { return Animal.prototype.speak.call(this) + ': woof'; };
  Dog.prototype.learn = function (t) { this.tricks.push(t); return this; };
  Dog.prototype.kind = 'dog';
  function Puppy(name) { Dog.call(this, name); this.age = 0; }
  Puppy.prototype = Object.create(Dog.prototype);
  Puppy.prototype.constructor = Puppy;
  Puppy.prototype.speak = function () { return Dog.prototype.speak.call(this).toUpperCase(); };

  // ---- 4. deep clone / merge / equal
  function deepClone(v) {
    if (v === null || typeof v !== 'object') return v;
    if (Array.isArray(v)) { var a = new Array(v.length); for (var i = 0; i < v.length; i++) a[i] = deepClone(v[i]); return a; }
    var o = {};
    for (var k in v) if (hasOwn.call(v, k)) o[k] = deepClone(v[k]);
    return o;
  }
  function deepMerge(target, source) {
    for (var k in source) {
      if (!hasOwn.call(source, k)) continue;
      var sv = source[k], tv = target[k];
      if (sv && typeof sv === 'object' && !Array.isArray(sv) && tv && typeof tv === 'object' && !Array.isArray(tv)) deepMerge(tv, sv);
      else target[k] = deepClone(sv);
    }
    return target;
  }
  function deepEqual(a, b) {
    if (a === b) return true;
    if (typeof a !== 'object' || typeof b !== 'object' || a === null || b === null) return a !== a && b !== b;
    if (Array.isArray(a) !== Array.isArray(b)) return false;
    var ka = Object.keys(a), kb = Object.keys(b);
    if (ka.length !== kb.length) return false;
    for (var i = 0; i < ka.length; i++) if (!hasOwn.call(b, ka[i]) || !deepEqual(a[ka[i]], b[ka[i]])) return false;
    return true;
  }
  function tree(rng, depth) {
    if (depth === 0 || rng() < 0.15) return rng() < 0.5 ? Math.floor(rng() * 1000) : 's' + Math.floor(rng() * 100);
    if (rng() < 0.3) { var a = []; for (var i = 0, n = 1 + Math.floor(rng() * 4); i < n; i++) a.push(tree(rng, depth - 1)); return a; }
    var o = {};
    for (var j = 0, m = 1 + Math.floor(rng() * 5); j < m; j++) o['f' + Math.floor(rng() * 12)] = tree(rng, depth - 1);
    return o;
  }

  var base, other;

  return {
    setup: function () {
      var rng = makeRng(99);
      base = tree(rng, 6); other = tree(rng, 6);
      if (typeof base !== 'object') base = { root: base };
      if (typeof other !== 'object') other = { root: other };
      base = { a: base, b: tree(rng, 6), c: [tree(rng, 5), tree(rng, 5)], d: other };
    },
    run: function () {
      var out = {}, i, j, k;
      // 1. polymorphic literal shapes
      var events = [], total = 0, byType = {};
      for (i = 0; i < 15000; i++) events.push(makeEvent(i));
      for (i = 0; i < events.length; i++) { total += describeEvent(events[i]); byType[events[i].type] = (byType[events[i].type] || 0) + 1; }
      out.shapes = total + ':' + Object.keys(byType).sort().map(function (t) { return t + byType[t]; }).join(',');

      // 2. dictionary with dynamic keys, delete, integer-like keys and enumeration
      var dict = {}, live = 0;
      for (i = 0; i < 12000; i++) {
        dict['k' + (i * 7 % 997)] = i;
        if (i % 3 === 0) delete dict['k' + ((i * 11) % 997)];
        if (i % 50 === 0) dict[i] = i;           // integer-like keys come first when enumerating
      }
      var keys = Object.keys(dict), forIn = 0, own = 0;
      for (k in dict) { forIn++; if (hasOwn.call(dict, k)) own++; }
      var numeric = keys.filter(function (x) { return /^\d+$/.test(x); });
      for (i = 0; i < 997; i++) if (('k' + i) in dict) live++;
      var entries = Object.entries(dict).slice(0, 12).map(function (e) { return e.join('='); }).join(',');
      out.dict = [keys.length, forIn, own, numeric.length, live, keys.slice(0, 6).join('/'), entries.length, hashString(5, entries)].join(',');

      // 3. prototype chains
      var animals = [], speech = 0, energy = 0, kinds = {};
      for (i = 0; i < 1500; i++) {
        var a = i % 3 === 0 ? new Animal('a' + i) : i % 3 === 1 ? new Dog('d' + i).learn('sit').learn('roll') : new Puppy('p' + i).learn('beg');
        a.eat(i % 5);
        animals.push(a);
      }
      for (j = 0; j < 4; j++) for (i = 0; i < animals.length; i++) {
        speech += animals[i].speak().length; energy += animals[i].energy;
        if (j === 0) { kinds[animals[i].kind] = (kinds[animals[i].kind] || 0) + 1; }
      }
      var protoChecks = 0;
      for (i = 0; i < animals.length; i++) if (Animal.prototype.isPrototypeOf(animals[i]) && animals[i] instanceof Dog === Dog.prototype.isPrototypeOf(animals[i])) protoChecks++;
      var ownNames = Object.getOwnPropertyNames(animals[2]).join('+') + '|' + Object.getOwnPropertyNames(Object.getPrototypeOf(animals[2])).sort().join('+');
      out.protos = [speech, energy, JSON.stringify(kinds), protoChecks, ownNames].join(',');

      // 4. deep clone, merge, equality
      var copy = deepClone(base), merged = deepMerge(deepClone(base), { a: { f3: { f1: 'patched' } }, d: base.a, x: [1, 2, { y: 3 }] });
      var same = deepEqual(base, copy), diff = deepEqual(base, merged), clones = 0;
      for (i = 0; i < 16; i++) { var c2 = deepClone(base); if (deepEqual(c2, base)) clones++; }
      var s1 = JSON.stringify(copy), s2 = JSON.stringify(merged);
      out.deep = [same, diff, clones, s1.length, s2.length, hashString(2166136261, s2).toString(16)].join(',');

      // 5. accessors and defineProperty
      var accessors = [], sum = 0, log = [];
      for (i = 0; i < 800; i++) {
        var o = { _v: i };
        Object.defineProperty(o, 'v', { get: function () { return this._v; }, set: function (n) { this._v = n | 0; log.length < 5 && log.push(n); }, enumerable: true, configurable: true });
        Object.defineProperties(o, { double: { get: function () { return this._v * 2; } }, tag: { value: 't' + i, writable: false, enumerable: false } });
        o.v = o.v + 1;
        accessors.push(o);
      }
      for (j = 0; j < 8; j++) for (i = 0; i < accessors.length; i++) sum += accessors[i].v + accessors[i].double;
      var descs = Object.getOwnPropertyDescriptors(accessors[7]);
      var frozen = Object.freeze({ a: 1, n: { b: 2 } });
      var assigned = Object.assign({}, accessors[3], { extra: 1 });
      out.accessors = [sum, Object.keys(descs).sort().join('+'), typeof descs.v.get, descs.tag.writable, Object.isFrozen(frozen), Object.isFrozen(frozen.n), JSON.stringify(assigned), log.join('/')].join(',');

      return out;
    },
    check: function (o) { return [o.shapes, o.dict, o.protos, o.deep, o.accessors].join('|'); }
  };
})();
