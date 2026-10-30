// A Proxy trap receives the key of a computed access whose name is not among
// the module's names (offset 0, left in current_string_lookup): the keys here
// are built at run time, so no literal spells them.
var seen = [];
var target = {};
var proxy = new Proxy(target, {
  get: function (t, key) { seen.push('get ' + key); return key === 'length' ? 2 : Number(key.slice(1)); },
  set: function (t, key, value) { seen.push('set ' + key + '=' + value); t[key] = value; return true; },
});
var prefix = String.fromCharCode(113);
for (var i = 7; i < 9; i++) {
  var key = prefix + (i * 1031);
  if (proxy[key] !== i * 1031) throw new Error('get ' + key + ': ' + proxy[key]);
  proxy[key] = i;
  if (target[key] !== i) throw new Error('set ' + key);
}
var log = seen.join(',');
if (log !== 'get q7217,set q7217=7,get q8248,set q8248=8') throw new Error(log);
var inherits = Object.create(proxy);
if (inherits[prefix + 4242] !== 4242) throw new Error('inherited get');
var arrayProxy = new Proxy([], { get: function (t, key) { return key === 'length' ? 2 : Number(key); } });
var keyed = [];
for (var j = 0; j < 2; j++) keyed.push(arrayProxy['' + (j + 31)]);
if (keyed.join() !== '31,32') throw new Error('array proxy keys ' + keyed.join());
if (JSON.stringify(arrayProxy) !== '[0,1]') throw new Error('stringify ' + JSON.stringify(arrayProxy));
