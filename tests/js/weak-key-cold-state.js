function equal(a,b) { if (!Object.is(a,b)) throw new Error(String(a) + ' != ' + String(b)); }
var maps = [new WeakMap(), new WeakMap()], set = new WeakSet(), sym = Symbol('cold');
function exercise(key) {
  maps[0].set(key, 1); maps[1].set(key, key); set.add(key);
  equal(maps[0].get(key), 1); equal(maps[1].get(key), key); equal(set.has(key), true);
  key[sym] = 'symbol';
  equal(key[sym], 'symbol'); equal(maps[0].get(key), 1); equal(set.has(key), true);
  key['dynamic name ' + 10] = 7;
  equal(key['dynamic name 10'], 7);
  Object.defineProperty(key, 'getter', {configurable: true, get: function() {return 8;}});
  equal(key.getter, 8); equal(maps[1].get(key), key);
  equal(maps[0].delete(key), true); equal(maps[0].has(key), false); equal(maps[1].has(key), true);
  equal(set.delete(key), true); equal(set.has(key), false); maps[0].set(key, 9);
  equal(maps[0].get(key), 9);
  delete key[sym]; equal(maps[1].has(key), true);
}
exercise({}); exercise([]); exercise(function() {}); exercise(new Date());
exercise(new Proxy({}, {})); exercise(Object('abc'));
var firstSymbol = {}; firstSymbol[sym] = 1; exercise(firstSymbol);
var frozen = Object.freeze({}); maps[0].set(frozen, 3); equal(maps[0].get(frozen), 3);
class Key {
  #secret = 1;
  static add(o) { return new this(o); }
  constructor(o) { if (o) return o; }
  read() { return this.#secret; }
}
var privateKey = new Key(); exercise(privateKey); equal(privateKey.read(), 1);
// Clone public property state without copying weak associations or brands.
var source = {x: 1}; source[sym] = 2; maps[0].set(source, 7);
var copy = {...source}; equal(copy.x, 1); equal(copy[sym], 2); equal(maps[0].has(copy), false);
class Base { constructor(o) { return o; } }
class Stamp extends Base { #value = 11; static read(o) { return o.#value; } }
var weakFirst = {}; maps[0].set(weakFirst, 12); new Stamp(weakFirst);
equal(Stamp.read(weakFirst), 11); equal(maps[0].get(weakFirst), 12);
var s = Symbol('weak'); maps[0].set(s, 5); equal(maps[0].get(s), 5);
print('ok');
