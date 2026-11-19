// Each mutation is observed at the same read and call sites.
function read(r) { return r.m; }
function call(r) { return r.m(); }
function check(label, r) {
    for (let i = 0; i < 12; ++i) { read(r); call(r); }
    console.log(label, call(r), read(r).name);
}
function first() { return this.tag + '1'; }
function second() { return this.tag + '2'; }
const root = {m: first}, middle = Object.create(root);
const top = Object.create(middle);
top.tag = 't';
check('two', top);
top.m = second;
check('own shadow', top);
delete top.m;
check('unshadow', top);
middle.m = second;
check('middle shadow', top);
delete middle.m;
root.m = second;
check('replace', top);
Object.defineProperty(root, 'm', {configurable: true, get() {
    if (this !== top) throw Error('wrong receiver');
    return first;
}});
check('getter', top);
delete root.m;
console.log('deleted', read(top));
const other = {m: second};
Object.setPrototypeOf(middle, other);
check('new holder', top);
Object.setPrototypeOf(top, {m:first});
check('new parent', top);
let traps = 0;
const wrapped = new Proxy({m:second}, {get(target, key, receiver) {
    if (key !== 'm' || receiver !== top) throw Error('trap receiver');
    ++traps;
    return target[key];
}});
Object.setPrototypeOf(middle, wrapped);
Object.setPrototypeOf(top, middle);
check('middle proxy', top);
console.log('traps', traps);
const rev = Proxy.revocable(top, {});
rev.revoke();
try { read(rev.proxy); } catch (e) { console.log('revoked', e.name); }
const dictionary = Object.create(other);
dictionary.tag = 'd';
for (let i = 0; i < 100; ++i) dictionary['key' + i] = i;
check('dictionary', dictionary);
dictionary.m = first;
check('dictionary own', dictionary);
delete dictionary.m;
check('dictionary delete', dictionary);
const wide = {};
for (let i = 0; i < 100; ++i) wide['k' + i] = i;
wide.m = first;
Object.setPrototypeOf(dictionary, wide);
check('dictionary holder', dictionary);
delete wide.k3;
check('holder slots moved', dictionary);
Object.defineProperty(wide, 'm', {get() { return second; }});
check('dictionary getter', dictionary);
for (let i = 0; i < 8; ++i) {
    const r = Object.create(i % 2 ? {m:first} : {z:1,m:second});
    r['layout' + i] = i;
    r.tag = '' + i;
    check('layout' + i, r);
}
const a = [], m = new Map();
function method(r) { return r.get; }
console.log('map', method(m) === Map.prototype.get);
m.get = first;
console.log('map shadow', method(m) === first);
Object.setPrototypeOf(a, {get:second});
console.log('array', method(a) === second);
a.get = first;
console.log('array shadow', method(a) === first);
// A cache hit still calls the actual function, including its lexical receiver.
const lexical = (function () { return () => this.tag; }).call({tag:'lexical'});
const swapped = Object.create({m:first});
swapped.tag = 'actual';
check('ordinary method', swapped);
Object.getPrototypeOf(swapped).m = lexical;
console.log('lexical replacement', call(swapped));
const events = [];
const actual = Object.create({m(x) { return x; }});
function withArgument(r) {
    return r.m((events.push('argument'), Object.setPrototypeOf(r, null), 23));
}
Object.defineProperty(Object.getPrototypeOf(actual), 'm', {get() {
    events.push(this === actual ? 'get' : 'wrong');
    return function (x) { events.push(this === actual ? 'call' : 'wrong'); return x; };
}});
console.log('order', withArgument(actual), events.join(','));
try { call({m: 1}); } catch (e) { console.log('noncallable', e.name); }

// Give dictionaries their own monomorphic sites before changing the receiver.
function dictionaryRead(r) { return r.m; }
function dictionaryCall(r) { return r.m(); }
const dictParent = {x: 0, m: first};
const observed = Object.create(dictParent);
for (let n = 0; n < 90; n++) observed['d' + n] = n;
observed.tag = 'D';
for (let n = 0; n < 20; n++) {
    if (dictionaryRead(observed) !== first || dictionaryCall(observed) !== 'D1') throw Error('warm');
}
Object.defineProperty(observed, 'm', {configurable:true, get() {
    if (this !== observed) throw Error('dictionary getter receiver');
    return second;
}});
console.log('watched dictionary shadow', dictionaryCall(observed));
delete observed.m;
console.log('watched dictionary delete', dictionaryRead(observed) === first);
Object.setPrototypeOf(observed, {m:second, unrelated:first});
console.log('watched dictionary relink', dictionaryCall(observed));

// The old holder's slot names a different property on the replacement.
// Both instances have exactly the same own shape.
function deepRead(r) { return r.m; }
const original = {prefix: 1, m: first}, changed = {m: second, unrelated: first};
const inner = Object.create(original), deep = Object.create(inner);
const peer = Object.create(Object.create(changed));
for (let n = 0; n < 20; n++) if (deepRead(deep) !== first) throw Error('deep warm');
console.log('same layout different prototype', deepRead(peer) === second);
Object.setPrototypeOf(inner, changed);
console.log('different holder slot', deepRead(deep) === second);
Object.defineProperty(changed, 'm', {configurable:true, get() {
    Object.defineProperty(changed, 'm', {configurable:true, value:first});
    return deepRead(peer) === first ? second : null;
}});
console.log('recursive getter', deepRead(deep) === second, deepRead(deep) === first);

// A named own Array property can move from a compact slot to a dictionary.
function arrayRead(value) { return value.item; }
const items = [];
items.item = first;
for (let n = 0; n < 20; n++) if (arrayRead(items) !== first) throw Error('array warm');
for (let n = 0; n < 80; n++) items['p' + n] = n;
items.item = second;
console.log('array dictionary', arrayRead(items) === second);
Object.defineProperty(items, 'item', {configurable:true, get() { return this === items ? first : null; }});
console.log('array getter', arrayRead(items) === first);
delete items.item;
Object.setPrototypeOf(items, {item:second});
console.log('array inherited', arrayRead(items) === second);
const dense = ['first', 'second'];
function indexRead(value) { return value['1']; }
console.log('indices', indexRead(dense), indexRead('ab'), indexRead({1:'different'}));

// Extensibility shares the anchor's identity word with the watch flag.
function readAfterPreventExtensions(r) { return r.m; }
const flagHolder = {m:first};
const flagMiddle = Object.create(flagHolder);
const flagReceiver = Object.create(flagMiddle);
for (let i = 0; i < 20; ++i) {
    if (readAfterPreventExtensions(flagReceiver) !== first) throw Error('flag warm');
}
Object.preventExtensions(flagMiddle);
Object.preventExtensions(flagHolder);
flagHolder.m = second;
console.log('nonextensible prototype', readAfterPreventExtensions(flagReceiver) === second);
delete flagHolder.m;
console.log('deleted from nonextensible prototype', readAfterPreventExtensions(flagReceiver));

// A callback may read inherited data from its caller's register window.
// Falling back for undefined or an accessor must observe the receiver once.
function fromArgument(value) { return value.payload; }
const leafHolder = {payload: 41};
const leafValue = Object.create(Object.create(leafHolder));
for (let i = 0; i < 64; ++i) {
    if (fromArgument(leafValue) !== 41) throw Error('leaf warm');
}
leafHolder.payload = undefined;
console.log('undefined inherited leaf', fromArgument(leafValue));
let leafGets = 0;
Object.defineProperty(leafHolder, 'payload', { configurable: true, get() {
    if (this !== leafValue) throw Error('leaf getter receiver');
    return ++leafGets;
}});
console.log('leaf getter once', fromArgument(leafValue), leafGets);
Object.defineProperty(leafValue, 'payload', {value: null});
console.log('leaf own shadow', fromArgument(leafValue), leafGets);

// Different own layouts can share the same missing prototype chain.
const fallbackProto = {};
const missingA = Object.create(fallbackProto), missingB = Object.create(fallbackProto);
missingA.left = 1;
missingB.right = 2;
function optionalName(receiver) { return receiver.optional; }
for (let i = 0; i < 64; ++i) {
    if (optionalName(i & 1 ? missingA : missingB) !== undefined) throw Error('expected missing');
}
missingB.optional = 17;
console.log('optional own', optionalName(missingB), optionalName(missingA));
const anotherAnchor = Object.create({optional: 23});
anotherAnchor.left = 1;
console.log('optional anchor', optionalName(anotherAnchor), optionalName(missingA));
Object.defineProperty(fallbackProto, 'optional', {configurable: true, get() {
    return this === missingA ? 31 : 37;
}});
console.log('optional descriptor', optionalName(missingA), optionalName(missingB));
delete missingB.optional;
console.log('optional unshadowed', optionalName(missingB));
