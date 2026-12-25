// Object.prototype.toString performs Get(ToObject(this), @@toStringTag): a
// Proxy above a wrapper prototype sees `get`, never `getPrototypeOf`.
const toString = Object.prototype.toString;
const parent = Object.getPrototypeOf(Number.prototype);
const log = [];
let receiver;
const proxy = new Proxy(parent, {
  get(target, key, self) {
    if (key !== Symbol.toStringTag) return Reflect.get(target, key, self);
    log.push('get'); receiver = self;
    return 'Trapped';
  },
  getPrototypeOf(target) { log.push('getPrototypeOf'); return Reflect.getPrototypeOf(target); },
});
Object.setPrototypeOf(Number.prototype, proxy);
let tag;
try { tag = toString.call(1); }
finally { Object.setPrototypeOf(Number.prototype, parent); }
console.log(tag, log.join(), typeof receiver, Object(receiver) === receiver && receiver.valueOf());

// Unchanged: data tags, boxed getter receivers and builtin tags.
console.log(toString.call(1), toString.call('s'), toString.call(true), toString.call(1n), toString.call(Symbol()));
Object.defineProperty(Number.prototype, Symbol.toStringTag, { configurable: true, get() { 'use strict'; return typeof this; } });
console.log(toString.call(1));
delete Number.prototype[Symbol.toStringTag];
console.log(toString.call(1));
