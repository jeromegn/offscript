function check(value, label) { if (!value) throw new Error(label); }
// SetIntegrityLevel defines [[Configurable]] false, and [[Writable]] false for
// data properties when frozen. The defineProperty trap must see no value, get,
// set or enumerable field.
var sym = Symbol();
var seen = {};
var proxy = new Proxy({ [sym]: 1, get foo() {}, set foo(_v) {} }, {
  defineProperty: function(target, key, descriptor) {
    seen[key] = descriptor;
    return Reflect.defineProperty(target, key, descriptor);
  },
});
Object.freeze(proxy);
check(seen[sym].configurable === false && seen[sym].writable === false, 'frozen data descriptor');
check(!('value' in seen[sym]) && !('enumerable' in seen[sym]), 'data descriptor has no value or enumerable');
check(seen.foo.configurable === false, 'accessor configurable');
check(!('get' in seen.foo) && !('set' in seen.foo) && !('enumerable' in seen.foo), 'accessor descriptor has no get, set or enumerable');
var sealed = new Proxy({ a: 1 }, {
  defineProperty: function(target, key, descriptor) {
    seen.sealed = descriptor;
    return Reflect.defineProperty(target, key, descriptor);
  },
});
Object.seal(sealed);
check(seen.sealed.configurable === false && !('writable' in seen.sealed) && !('value' in seen.sealed), 'sealed descriptor is configurable only');
