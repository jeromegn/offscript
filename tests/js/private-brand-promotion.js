"use strict";

function check(condition, what) {
  if (!condition) throw new Error(what);
}

const symbol = Symbol("marker");
const weak = new WeakMap();
const set = new WeakSet();
const collect = JAWSM.collectGarbage;

class ReturnObject {
  constructor(value) { return value; }
}
class Counter extends ReturnObject {
  #value = 1;
  static has(value) { return #value in value; }
  static read(value) { return value.#value; }
  static update(value) { return ++value.#value; }
}
class Other extends ReturnObject {
  #value = 40;
  #next() { return ++this.#value; }
  static update(value) { return value.#next(); }
}

// A private brand may be the only state on a previously unmodified map.
for (let mode = 0; mode < 5; mode++) {
  const value = {};
  new Counter(value);
  check(!weak.has(value) && !set.has(value), "no weak state");
  check(weak.get(value) === undefined && !weak.delete(value), "unbound map");
  check(Reflect.ownKeys(value).length === 0 && Counter.has(value), "private only");
  collect();
  check(Counter.update(value) === 2, "survives collection");

  const key = "computed key " + mode;
  if (mode === 0) weak.set(value, 7);
  if (mode === 1) value[symbol] = 11;
  if (mode === 2) new Other(value);
  if (mode === 3) value[key] = 13;
  if (mode === 4) set.add(value);
  check(Counter.read(value) === 2, "original brand");
  if (mode !== 2) new Other(value);
  if (mode !== 0) weak.set(value, 7);
  if (mode !== 1) value[symbol] = 11;
  if (mode !== 3) value[key] = 13;
  if (mode !== 4) set.add(value);
  collect();
  check(value[symbol] === 11 && value[key] === 13, "symbol and dynamic name");
  check(weak.get(value) === 7 && set.has(value), "weak entries");
  check(Other.update(value) === 41 && Counter.update(value) === 3, "distinct brands");
  const copy = { ...value };
  check(!Counter.has(copy) && !weak.has(copy) && !set.has(copy), "no hidden state in spread");
  check(copy[symbol] === 11 && copy[key] === 13, "public state in spread");
  let duplicate = false;
  try { new Counter(value); } catch (e) { duplicate = e instanceof TypeError; }
  check(duplicate && Counter.read(value) === 3, "duplicate brand");
}

// Promote while a later field is still uninitialized.
class Initializing {
  #early = 3;
  field = this.install();
  #late = 9;
  install() {
    this[symbol] = this.#early;
    weak.set(this, this);
    collect();
    check(!(#late in this), "field order");
    return this.#early++;
  }
  read() { return this.#early + this.#late; }
}
const initialized = new Initializing();
check(initialized.read() === 13 && initialized.field === 3, "initialization resumed");
check(initialized[symbol] === 3 && weak.get(initialized) === initialized, "initializer state");

// A weak table can precede or follow the brand on a separate property map.
for (const receiver of [Object.freeze({}), [], function () {}]) {
  new Counter(receiver);
  check(!set.has(receiver), "brand alone");
  set.add(receiver);
  collect();
  check(set.has(receiver) && Counter.update(receiver) === 2, "brand first");
}

for (const receiver of [{}, [], function () {}]) {
  set.add(receiver);
  new Counter(receiver);
  check(set.has(receiver) && Counter.update(receiver) === 2, "weak first");
  check(set.delete(receiver) && Counter.read(receiver) === 2, "removed weak entry");
}

class Outer {
  static #value = 17;
  static get(value) {
    class Reader { #delta = 2; read() { return value.#value + this.#delta; } }
    return new Reader().read();
  }
}
weak.set(Outer, 1);
check(Outer.get(Outer) === 19 && weak.get(Outer) === 1, "nested static environment");
print("ok");
