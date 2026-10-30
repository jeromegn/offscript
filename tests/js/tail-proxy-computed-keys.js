function check(value, label) { if (!value) throw new Error(label); }
// A computed key reaches a proxy's set trap as its property key.
var seen = [];
var proxy = new Proxy({}, { set: function(target, key, value) { seen.push(String(key)); return true; } });
var key = 'ab' + 'cd';
proxy[key] = 1;
proxy[1.5] = 2;
var number = 7;
proxy[number] = 3;
check(seen.join(',') === 'abcd,1.5,7', 'proxy set keys: ' + seen.join(','));
// A typed array with a canonical numeric key does not reach the prototype
// chain through a proxy receiver.
var calls = 0;
Object.defineProperty(Float64Array.prototype, '1.5', {
  get: function() { throw new Error('getter reached'); },
  set: function() { throw new Error('setter reached'); },
  configurable: true,
});
var target = new Float64Array([0]);
var receiver = new Proxy(Object.create(target), {
  defineProperty: function(t, k, d) { calls++; return Reflect.defineProperty(t, k, d); },
});
var value = { valueOf: function() { throw new Error('value coerced'); } };
receiver[1.5] = value;
check(calls === 0, 'no defineProperty trap for an invalid index');
delete Float64Array.prototype['1.5'];
