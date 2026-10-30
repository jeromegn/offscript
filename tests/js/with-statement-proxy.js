// Object environment operations on a Proxy binding object, in the order
// the specification observes them (HasBinding, GetBindingValue,
// SetMutableBinding, DeleteBinding, WithBaseObject).
function same(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ": " + String(actual) + " !== " + String(expected));
}
var log = [];
var env = { p: 0, f: function () { return this; }, gone: 1 };
var proxy = new Proxy(env, {
  has(t, k) { log.push("has:" + String(k)); return Reflect.has(t, k); },
  get(t, k, r) { log.push("get:" + String(k)); return Reflect.get(t, k, r); },
  set(t, k, v, r) { log.push("set:" + String(k)); return Reflect.set(t, k, v, r); },
  deleteProperty(t, k) { log.push("delete:" + String(k)); return Reflect.deleteProperty(t, k); },
});
function take() { var result = log.join(); log = []; return result; }

with (proxy) { p; }
same(take(), "has:p,get:Symbol(Symbol.unscopables),has:p,get:p", "read");
with (proxy) { p = 1; }
same(take(), "has:p,get:Symbol(Symbol.unscopables),has:p,set:p", "write");
with (proxy) { p += 1; }
same(take(), "has:p,get:Symbol(Symbol.unscopables),has:p,get:p,has:p,set:p", "compound assignment");
with (proxy) { p++; }
same(take(), "has:p,get:Symbol(Symbol.unscopables),has:p,get:p,has:p,set:p", "update");
var receiver;
with (proxy) { receiver = f(); }
// The assignment target is resolved first, through the proxy too.
same(take(), "has:receiver,has:f,get:Symbol(Symbol.unscopables),has:f,get:f", "call");
same(receiver, proxy, "the call's this is the binding object");
with (proxy) { typeof absent; }
same(take(), "has:absent", "typeof an absent name");
with (proxy) { delete gone; }
same(take(), "has:gone,get:Symbol(Symbol.unscopables),delete:gone", "delete");
same(env.p, 3, "values reached the target");

// A has trap that throws aborts resolution.
var throwing = new Proxy({}, { has() { throw new RangeError("trap"); } });
var caught;
try { with (throwing) { anything; } } catch (error) { caught = error; }
same(caught instanceof RangeError, true, "a throwing has trap propagates");

// unscopables is read once per resolution, from the binding object.
var reads = 0;
var outerX = { x: 7 };
var flag = true;
with (outerX) {
  with ({ x: 4, get [Symbol.unscopables]() { reads++; return { x: flag = !flag }; } }) {
    x++;
  }
}
same(reads, 1, "one unscopables read");
same(outerX.x, 7, "the outer object is untouched");
print("with proxy ok");
