// Computed-key stores to existing properties of entries-form (dictionary)
// objects: writable data is replaced in place; read-only, accessor, frozen,
// sealed and global cases keep their semantics.
'use strict';
var out = [];
var dict = {};
for (var i = 0; i < 80; i++) dict['k' + i] = i;
delete dict.k3;
for (var r = 0; r < 3; r++) for (i = 0; i < 80; i++) dict['k' + i] = (dict['k' + i] || 0) + 1;
out.push(dict.k0, dict.k3, dict.k79, Object.keys(dict).length, Object.keys(dict)[79]);
Object.defineProperty(dict, 'ro', { value: 1, writable: false, enumerable: true, configurable: true });
try { dict['r' + 'o'] = 2; out.push('no throw'); } catch (e) { out.push(e instanceof TypeError, dict.ro); }
var log = [];
Object.defineProperty(dict, 'acc', { get: function () { return 'g'; }, set: function (v) { log.push(v); }, enumerable: true, configurable: true });
dict['a' + 'cc'] = 5; dict['a' + 'cc'] = 6;
out.push(log.join(','), dict.acc);
var frozen = Object.freeze(Object.assign({}, dict));
try { frozen['k' + 1] = 100; out.push('no throw'); } catch (e) { out.push(e instanceof TypeError, frozen.k1); }
var sealed = Object.seal(Object.assign({}, dict));
sealed['k' + 2] = 'sealed write';
try { sealed['new' + 'Key'] = 1; out.push('no throw'); } catch (e) { out.push(e instanceof TypeError); }
out.push(sealed.k2, 'newKey' in sealed);
// Inherited read-only and setter properties when the own property is absent.
var proto = {};
for (i = 0; i < 70; i++) proto['p' + i] = i;
Object.defineProperty(proto, 'locked', { value: 'proto', writable: false });
var child = Object.create(proto);
try { child['lock' + 'ed'] = 'own'; out.push('no throw'); } catch (e) { out.push(e instanceof TypeError, child.locked); }
child['p' + 5] = 'shadow';
out.push(child.p5, proto.p5);
// Global properties.
globalThis['dyn' + 'Global'] = 1;
globalThis['dyn' + 'Global'] = 2;
out.push(globalThis.dynGlobal);
// Word counting with fresh strings.
var text = 'the cat and the dog and the bird', freq = {};
for (var j = 0; j < 70; j++) freq['w' + j] = 0;
text.split(' ').forEach(function (w) { freq[w.slice(0)] = (freq[w] || 0) + 1; });
out.push(freq.the, freq.and, freq.cat, Object.keys(freq).length);
print(out.join(' '));
