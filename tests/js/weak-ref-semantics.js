const target = {};
const weak = new WeakRef(target);
console.log(weak.deref() === target, WeakRef.length, WeakRef.prototype.deref.length);
console.log(Object.prototype.toString.call(weak), Object.getPrototypeOf(weak) === WeakRef.prototype);
console.log(Object.getOwnPropertyDescriptor(WeakRef, "prototype").writable);
class Sub extends WeakRef {}
const sub = new Sub(target);
console.log(sub instanceof Sub, sub instanceof WeakRef, sub.deref() === target);
const symbol = Symbol();
console.log(new WeakRef(symbol).deref() === symbol);
for (const operation of [
  () => new WeakRef(1),
  () => new WeakRef(Symbol.for("shared")),
  () => WeakRef(target),
  () => WeakRef.prototype.deref.call({}),
  () => WeakRef.prototype.deref.call(new FinalizationRegistry(() => {})),
  () => FinalizationRegistry.prototype.unregister.call(weak, target),
  () => WeakRef.prototype.deref.call(new Proxy(weak, {})),
  () => new WeakRef.prototype.deref(),
]) {
  try {
    operation();
    console.log("no error");
  } catch (error) {
    console.log(error.name);
  }
}
