// Built-ins must use [[Get]] for symbol methods even when the Proxy is
// several levels above the receiver and the original target has no hook.
class Base {}
class Middle extends Base {}
class Child extends Middle {}
const value = new Child();
function check(x) { return x instanceof Child; }
for (let i = 0; i < 1500; i++) {
  if (!check(value) || check({})) throw new Error("initial chain");
}
let calls = 0;
const parent = new Proxy(Base, {
  get(target, key, receiver) {
    if (key !== Symbol.hasInstance) return Reflect.get(target, key, receiver);
    if (receiver !== Child) throw new Error("wrong receiver");
    calls++;
    return function (x) { return this === Child && x === 42; };
  }
});
Object.setPrototypeOf(Middle, parent);
console.log(check(value), check(42), calls);
Object.setPrototypeOf(Middle, Base);
console.log(check(value), check(42), calls);

const marker = {};
let seen;
const source = Object.create(Object.create(new Proxy({}, {
  get(target, key, receiver) {
    if (key === Symbol.iterator) {
      seen = receiver;
      return function () { throw marker; };
    }
    return Reflect.get(target, key, receiver);
  }
})));
try { Array.from(source); }
catch (e) { console.log(e === marker, seen === source); }

const revocable = Proxy.revocable(Base, {});
Object.setPrototypeOf(Middle, revocable.proxy);
revocable.revoke();
try { check(value); }
catch (e) { console.log(e instanceof TypeError); }
