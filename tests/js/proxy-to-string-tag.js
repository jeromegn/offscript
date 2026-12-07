const toString = Object.prototype.toString;
function show(label, f) {
    try { console.log(label + ": " + f()); }
    catch (e) { console.log(label + ": throws " + e.constructor.name); }
}

const tagged = Object.defineProperty({}, Symbol.toStringTag, {value: "X"});
show("target tag", () => toString.call(new Proxy(tagged, {})));
show("inherited target tag", () => toString.call(new Proxy(Object.create(tagged), {})));
show("plain proxy", () => toString.call(new Proxy({}, {})));
const trapped = (value) => new Proxy({}, { get(t, k) { return k === Symbol.toStringTag ? value : undefined; } });
show("trap string", () => toString.call(trapped("Trap")));
show("trap number", () => toString.call(trapped(123)));
show("trap null", () => toString.call(trapped(null)));
show("trap object", () => toString.call(trapped({})));
show("trap receiver", () => {
    const p = new Proxy({}, { get(t, k, r) { return k === Symbol.toStringTag ? String(r === p) : undefined; } });
    return toString.call(p);
});
show("trap throws", () => toString.call(new Proxy({}, { get() { throw new RangeError("boom"); } })));
show("nested", () => toString.call(new Proxy(new Proxy(tagged, {}), {})));
show("nested trap", () => toString.call(new Proxy(trapped("Inner"), {})));

show("array", () => toString.call(new Proxy([], {})));
const arrayTrap = (value) => new Proxy([], { get(t, k) { return k === Symbol.toStringTag ? value : t[k]; } });
show("array custom", () => toString.call(arrayTrap("Custom")));
show("array non-string", () => toString.call(arrayTrap(123)));
show("array undefined", () => toString.call(arrayTrap(undefined)));
show("nested array", () => toString.call(new Proxy(new Proxy([], {}), {})));

const revocable = Proxy.revocable({}, {});
revocable.revoke();
show("revoked", () => toString.call(revocable.proxy));
const revocableArray = Proxy.revocable([], {});
revocableArray.revoke();
show("revoked array", () => toString.call(revocableArray.proxy));
const inner = Proxy.revocable({}, {});
const outer = new Proxy(inner.proxy, {});
inner.revoke();
show("revoked inner", () => toString.call(outer));

show("function", () => toString.call(new Proxy(function () {}, {})));
show("function custom", () => toString.call(new Proxy(function () {}, { get(t, k) { return k === Symbol.toStringTag ? "Fn" : t[k]; } })));
show("date", () => toString.call(new Proxy(new Date(0), {})));
show("regexp", () => toString.call(new Proxy(/x/, {})));
show("error", () => toString.call(new Proxy(new Error("e"), {})));
show("arguments", () => toString.call(new Proxy((function () { return arguments; })(), {})));
show("map", () => toString.call(new Proxy(new Map(), {})));

let getterCalls = 0;
const getterObject = { get [Symbol.toStringTag]() { getterCalls++; return "Getter"; } };
show("ordinary getter", () => toString.call(getterObject) + " " + getterCalls);
show("ordinary", () => toString.call({}));
show("ordinary array", () => toString.call([]));
show("string", () => toString.call("s"));
show("map direct", () => toString.call(new Map()));
show("String(proxy)", () => String(new Proxy(tagged, {})));
show("proto proxy target", () => toString.call(Object.create(new Proxy(tagged, {}))));
show("proto proxy trap receiver", () => {
  var child;
  var p = new Proxy({}, { get(t, k, r) { return k === Symbol.toStringTag ? String(r === child) : undefined; } });
  child = Object.create(p);
  return toString.call(child);
});
