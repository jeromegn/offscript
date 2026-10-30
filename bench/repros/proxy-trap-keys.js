// Proxy traps that forward a computed string key to Reflect.set with the proxy as receiver
// corrupt the key: the property is created under a key that Object.keys cannot print and
// delete cannot remove. Also: get traps see NaN for +k on arr[-1]. (app-proxy in the scoreboard.)
// Expected on a correct engine: prints ok.
var failures = [];
var target = {};
var p = new Proxy(target, { set(t, k, v, r) { return Reflect.set(t, k, v, r); } });
var key = 'i' + 0;
p[key] = 1;
if (Object.keys(target).join() !== 'i0') failures.push('keys after set: ' + Object.keys(target).join());
delete p[key];
if (Object.keys(target).length !== 0) failures.push('delete left: ' + Object.keys(target).join());

var seenKeys = [];
var negative = new Proxy([], { get(t, k, r) { seenKeys.push(typeof k + ':' + String(k)); return Reflect.get(t, k, r); } });
negative[-1];
if (seenKeys.join() !== 'string:-1') failures.push('get trap key for arr[-1]: ' + seenKeys.join());

var list = new Proxy([10, 20, 30], { get(t, k, r) { return Reflect.get(t, k, r); } });
if (list[list.length - 1] !== 30) failures.push('list[length-1] through a get trap: ' + list[list.length - 1]);
if (failures.length) throw new Error(failures.join('; '));
print('ok');
