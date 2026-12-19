"use strict";
function check(ok, reason) { if (!ok) throw new Error(reason); }

// A field can expose the object before later fields are initialized.
let escaped;
class Fields {
  #first = 1;
  #second;
  hook = this.before();
  #third = 3;
  #fourth;
  #value = 0;
  get #pair() { return this.#value; }
  set #pair(v) { this.#value = v; }
  before() {
    escaped = this;
    check(this.#first === 1 && this.#second === undefined, "prior fields");
    check(!(#third in this), "future field");
    let failed = false;
    try { this.#third = 0; } catch (e) { failed = e instanceof TypeError; }
    check(failed, "write before initialization");
    this.#second = 2;
    return this.#second;
  }
  change(n) { this.#fourth = n; this.#pair = n + 1; }
  read() { return [this.hook, this.#second, this.#third, this.#fourth, this.#pair].join(); }
}
class Child extends Fields {
  #third = "child";
  #fourth;
  own() { this.#fourth = true; return this.#third + this.#fourth; }
}
for (let i = 0; i < 32; i++) {
  let x = i % 2 ? new Fields() : new Child();
  check(escaped === x, "receiver identity");
  x.change(i);
  check(x.read() === "2,2,3," + i + "," + (i + 1), "field assignment");
  if (x instanceof Child) check(x.own() === "childtrue", "second brand");
}

// The static private slot and instance storage do not share one index.
class Mixed {
  static #a = 10;
  #b = Mixed.#a;
  #c = 12;
  run() { this.#c += 1; return this.#b + this.#c; }
}
check(new Mixed().run() === 23, "mixed storage");

// Reusing the same receiver for a second initialization must still fail.
class Reuse { constructor(o) { return o; } }
class Stamp extends Reuse { #a; #b; #c = 3; }
const target = {};
new Stamp(target);
let failed = false;
try { new Stamp(target); } catch (e) { failed = e instanceof TypeError; }
check(failed, "duplicate initialization");

// A later group of fields still observes prototype changes made mid-call.
function RequestState(id, sideEffect) {
  this.id = id;
  this.list = sideEffect(this);
  this.done = false;
  this.error = null;
  this.pending = true;
}
for (let i = 0; i < 32; i++) new RequestState(i, () => []);
let events = [];
const changed = new RequestState(33, current => {
  Object.defineProperty(RequestState.prototype, "error", {
    set(v) { events.push(this.id, this.done, "pending" in this, v === null); }
  });
  return [current.id];
});
check(events.join() === "33,false,false,true", "inherited setter order");
check(Object.keys(changed).join() === "id,list,done,pending", "own fields");
print("ok");
