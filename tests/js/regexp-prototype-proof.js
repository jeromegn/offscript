// The built-ins skip %RegExp.prototype%'s flag getters while its layout and
// exec are the original ones. Every change must be observed, also where the
// keys, their order and their visible attributes return to the original.
// The exec cases come first: they alone leave the original layout in place.
function check(condition, message) { if (!condition) throw new Error(message); }
const proto = RegExp.prototype;
const keys = ['flags', 'hasIndices', 'global', 'ignoreCase', 'multiline', 'dotAll', 'unicode', 'unicodeSets', 'sticky'];
const original = {};
for (const key of keys) original[key] = Object.getOwnPropertyDescriptor(proto, key);
const exec = proto.exec;
let hits = 0;

function run() {
  hits = 0;
  check('a-b'.split(/-/).join() === 'a,b', 'split');
  return hits;
}
function warm(label) { for (let i = 0; i < 3; i++) check(run() === 0, label + ': not restored'); }
function counting(key) {
  const get = original[key].get;
  return function () { hits++; return get.call(this); };
}
function restore(key) { Object.defineProperty(proto, key, original[key]); }

warm('original');

// exec is writable: its value changes with no change of layout.
function observed(label) {
  let calls = 0;
  const patched = function (text) { calls++; return exec.call(this, text); };
  label(patched);
  check('a-b'.replace(/-/, '+') === 'a+b' && calls === 1, 'exec: ' + label);
  proto.exec = exec;
  warm('exec');
}
observed(f => { proto.exec = f; });
observed(f => { proto['ex' + 'ec'] = f; });
observed(f => { Reflect.set(proto, 'exec', f); });
observed(f => { Object.assign(proto, { exec: f }); });
observed(f => { Reflect.defineProperty(proto, 'exec', { value: f }); });
proto.exec = 1;
check('a-b'.replace(/-/, '+') === 'a+b', 'exec that is not callable');
proto.exec = exec;
warm('exec');

// A change from guest code inside a built-in, after its first check.
const limited = 'a-b-c'.split(/-/, { valueOf() { proto.exec = () => null; return 5; } });
proto.exec = exec;
check(limited.length === 1, 'exec changed by the limit');
warm('limit');

for (const key of keys) {
  // The same attributes as far as a program can see.
  warm(key);
  check(Reflect.defineProperty(proto, key, { get: counting(key), configurable: true }), key);
  check(run() === 1 && run() === 1, key + ': Reflect.defineProperty');
  restore(key);

  // Only `get` given: the attributes stay.
  warm(key);
  Object.defineProperty(proto, key, { get: counting(key) });
  check(run() === 1, key + ': Object.defineProperty');
  restore(key);

  // The legacy method changes the getter and enumerable; undoing only the
  // attribute leaves the new getter.
  warm(key);
  proto.__defineGetter__(key, counting(key));
  check(run() === 1, key + ': __defineGetter__');
  Object.defineProperty(proto, key, { enumerable: false });
  check(run() === 1, key + ': __defineGetter__, original attributes');
  restore(key);

  // A setter alone leaves the getter.
  warm(key);
  proto.__defineSetter__(key, function () {});
  check(run() === 0, key + ': __defineSetter__');
  Object.defineProperty(proto, key, { get: counting(key), set: undefined, enumerable: false });
  check(run() === 1, key + ': getter after setter');
  restore(key);

  // Through a data property and back.
  warm(key);
  Object.defineProperty(proto, key, { value: key === 'flags' ? 'g' : false, writable: true });
  check(run() === 0, key + ': data property');
  Object.defineProperty(proto, key, { get: counting(key), enumerable: false });
  check(run() === 1, key + ': accessor after data');
  restore(key);
}
warm('getters');

// sticky is the last key: deleting and adding it restores the key order.
delete proto.sticky;
check(run() === 0, 'deleted sticky');
Object.defineProperty(proto, 'sticky', { get: counting('sticky'), enumerable: false, configurable: true });
check(run() === 1, 'sticky added again');
restore('sticky');
warm('sticky');

// The same with every key from exec on, in the original order.
const names = Object.getOwnPropertyNames(proto);
const tail = names.slice(names.indexOf('exec'));
const saved = tail.map(name => Object.getOwnPropertyDescriptor(proto, name));
for (const name of tail) delete proto[name];
tail.forEach((name, i) => Object.defineProperty(proto, name,
  name === 'unicode' ? { ...saved[i], get: counting(name) } : saved[i]));
check(run() === 1, 'rebuilt prototype');
restore('unicode');
warm('rebuilt');

// More keys than a compact map holds: a dictionary from here on.
for (let i = 0; i < 100; i++) proto['extra' + i] = i;
check(run() === 0, 'dictionary');
for (let i = 0; i < 100; i++) delete proto['extra' + i];
for (const key of keys) {
  Object.defineProperty(proto, key, { get: counting(key) });
  check(run() === 1, key + ': dictionary defineProperty');
  restore(key);
  proto.__defineGetter__(key, counting(key));
  Object.defineProperty(proto, key, { enumerable: false });
  check(run() === 1, key + ': dictionary __defineGetter__');
  restore(key);
  check(run() === 0, key + ': dictionary restored');
}
observed(f => { proto.exec = f; });
console.log('ok');
