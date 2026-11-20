// The Proxy constructor does not read its prototype when constructing a
// proxy, but OrdinaryHasInstance still performs Get(C, "prototype").
let reads = 0;
let prototype = 7;
Object.defineProperty(Proxy, "prototype", {
    configurable: true,
    get() { ++reads; return prototype; }
});
try { void ({} instanceof Proxy); } catch (e) { console.log(e.name); }
console.log(0 instanceof Proxy, reads);
prototype = {};
console.log(Object.create(prototype) instanceof Proxy, reads);
