function present(o) { return "feature" in o; }
let count = 0;
const proto = {}, other = {};
const a = Object.create(proto), b = Object.create(other);
a.id = b.id = 1;
for (let i = 0; i < 100; ++i) count += present(a);
Object.defineProperty(proto, "feature", {configurable: true, get() { throw Error("getter"); }});
console.log(count, present(a), present(b));
delete proto.feature;
console.log(present(a));
b.feature = undefined;
console.log(present(b), present(a));
Object.setPrototypeOf(a, new Proxy({}, {has(t, key) { return key === "feature"; }}));
console.log(present(a));

function zero(o) { return "0" in o; }
const array = [,], arrayChild = Object.create(array);
console.log(zero(array), zero(arrayChild));
array[0] = undefined;
console.log(zero(array), zero(arrayChild));
const dictionary = { ["z".repeat(80)]: 2 };
for (let i = 0; i < 64; ++i) present(dictionary);
dictionary.feature = false;
console.log(present(dictionary));
delete dictionary.feature;
console.log(present(dictionary));
