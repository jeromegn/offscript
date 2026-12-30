// Inherited reads from receivers that no property site can describe
// (Functions, Arrays, primitives, typed arrays, dictionaries) are answered
// from a shared record of the prototype chain. The record must follow every
// change to that chain and must never hide an own property.
const log = [];
function show(label, value) { log.push(label + ": " + String(value)); }

// One site for every receiver, so that none of them stays in its cell.
function readMark(target) { return target.mark; }
function readLength(target) { return target.length; }
function readPush(target) { return target.push; }
function readToJSON(target) { return target.toJSON; }
function readName(target) { return target.name; }

class Base { static inherited() { return "base"; } }
class Derived extends Base {}
class Leaf extends Derived {}
class Bytes extends Uint8Array {}
class MoreBytes extends Bytes {}
class Deep extends MoreBytes {}
const nullProto = Object.create(null);
nullProto.a = 1;
const dictionary = {};
for (let i = 0; i < 80; i++) dictionary["key" + i] = i;
delete dictionary.key3;

const receivers = [
  ["function", function () {}], ["arrow", () => 1], ["class", Leaf], ["array", [1, 2, 3]],
  ["string", "abc"], ["number", 5], ["float", 1.5], ["boolean", true], ["symbol", Symbol("s")],
  ["bigint", 5n], ["bytes", new Uint8Array(4)], ["subclass", new Deep(6)], ["view", new DataView(new ArrayBuffer(8))],
  ["null-proto", nullProto], ["dictionary", dictionary], ["object", { own: 1 }], ["date", new Date(0)],
  ["map", new Map()], ["boxed", new String("xyz")], ["bound", readMark.bind(null)],
  ["proxy", new Proxy({}, { get(_, key) { return "proxy " + String(key); } })],
  ["function proxy", new Proxy(function () {}, { get(_, key) { return "function proxy " + String(key); } })],
];
function sweep(label, read) {
  const seen = [];
  for (let round = 0; round < 3; round++) {
    const line = receivers.map(([name, value]) => {
      let result;
      try { result = read(value); } catch (error) { result = error.name; }
      return name + "=" + (typeof result === "function" ? "fn " + result.name : String(result));
    }).join(", ");
    if (!seen.includes(line)) seen.push(line);
  }
  show(label, seen.join(" | "));
}

sweep("absent", readMark);
Object.prototype.mark = "object";
sweep("on Object.prototype", readMark);
Function.prototype.mark = "function";
sweep("on Function.prototype", readMark);
Array.prototype.mark = "array";
String.prototype.mark = "string";
Number.prototype.mark = "number";
sweep("on Array, String and Number.prototype", readMark);
Uint8Array.prototype.mark = "bytes";
sweep("on Uint8Array.prototype", readMark);
Bytes.prototype.mark = "subclass";
sweep("on a typed array subclass", readMark);
Base.mark = "base";
sweep("on a parent class", readMark);
Derived.mark = "derived";
sweep("on a nearer parent class", readMark);
delete Derived.mark;
delete Base.mark;
delete Bytes.prototype.mark;
delete Uint8Array.prototype.mark;
delete Number.prototype.mark;
delete String.prototype.mark;
sweep("after deletes", readMark);

// A getter sees the receiver, also a primitive one.
Object.defineProperty(Object.prototype, "mark", {
  configurable: true,
  get() { "use strict"; return typeof this; },
});
delete Array.prototype.mark;
delete Function.prototype.mark;
sweep("getter", readMark);
Object.defineProperty(Object.prototype, "mark", { configurable: true, writable: true, value: "value again" });
sweep("value again", readMark);
Object.prototype.mark = "written";
sweep("written", readMark);

// Own properties hide the record.
const owned = [function () {}, class extends Base {}, [1], new Uint8Array(1), new Deep(1), {}];
for (const value of owned) {
  const before = readMark(value);
  value.mark = "own";
  const during = readMark(value);
  delete value.mark;
  show("own", before + " " + during + " " + readMark(value));
}
delete Object.prototype.mark;
sweep("absent again", readMark);

// Changed links.
const functions = [function () {}, class {}, Leaf];
const parent = { mark: "parent object" };
for (const value of functions) {
  const before = readMark(value);
  Object.setPrototypeOf(value, parent);
  const during = readMark(value);
  Object.setPrototypeOf(value, null);
  const without = readMark(value);
  Object.setPrototypeOf(value, Function.prototype);
  show("own link", [before, during, without, readMark(value)].join(" "));
}
class Middle extends Base {}
class Below extends Middle {}
show("linked", readMark(Below) + " " + Below.inherited());
Object.setPrototypeOf(Middle, { mark: "relinked", inherited() { return "other"; } });
show("linked", readMark(Below) + " " + Below.inherited());
Object.setPrototypeOf(Middle, Base);
show("linked", readMark(Below) + " " + Below.inherited());
const list = [1, 2];
show("list", readMark(list));
Object.setPrototypeOf(list, { __proto__: Array.prototype, mark: "list" });
show("list", readMark(list) + " " + readPush(list).name);
Object.setPrototypeOf(list, null);
show("list", readMark(list) + " " + readPush(list) + " " + readLength(list));
Object.setPrototypeOf(Bytes.prototype, { __proto__: Uint8Array.prototype, mark: "inserted" });
show("bytes", readMark(new Deep(2)) + " " + readLength(new Deep(2)));
Object.setPrototypeOf(Bytes.prototype, Uint8Array.prototype);
show("bytes", readMark(new Deep(2)) + " " + readLength(new Deep(2)));

// A Proxy in the chain answers for its receivers.
const proxied = function () {};
Object.setPrototypeOf(proxied, new Proxy(Function.prototype, {
  get(target, key, receiver) { return key === "mark" ? "trap " + (receiver === proxied) : Reflect.get(target, key, receiver); },
}));
for (let i = 0; i < 3; i++) show("proxied", readMark(proxied));

sweep("length", readLength);
sweep("push", readPush);
sweep("toJSON", readToJSON);
sweep("name", readName);

// The length of a typed array below further prototypes.
const deep = new Deep(9);
const resizable = new ArrayBuffer(8, { maxByteLength: 16 });
const tracking = new Deep(resizable);
const fixed = new Deep(resizable, 4, 4);
function lengths() { return [deep, tracking, fixed].map(readLength).join(" "); }
for (let i = 0; i < 3; i++) lengths();
show("typed lengths", lengths());
resizable.resize(12);
show("grown", lengths());
resizable.resize(6);
show("shrunk", lengths());
resizable.resize(8);
show("back", lengths());
Object.defineProperty(MoreBytes.prototype, "length", { configurable: true, get() { return "shadow"; } });
show("shadowed", lengths());
delete MoreBytes.prototype.length;
show("unshadowed", lengths());
Object.defineProperty(deep, "length", { configurable: true, value: "own" });
show("own length", lengths());
delete deep.length;
const typed = Object.getPrototypeOf(Uint8Array.prototype);
const original = Object.getOwnPropertyDescriptor(typed, "length");
Object.defineProperty(typed, "length", { configurable: true, get() { return "patched " + original.get.call(this); } });
show("patched", lengths() + " " + readLength(new Uint8Array(3)));
Object.defineProperty(typed, "length", original);
show("restored", lengths() + " " + readLength(new Uint8Array(3)));

// Names of the lazily made properties of a function.
function plain(a, b) {}
Function.prototype.prototype = "inherited prototype";
show("lazy", [plain.length, plain.name, typeof plain.prototype, (() => 1).prototype].join(" "));
delete Function.prototype.prototype;
show("lazy", (() => 1).prototype);

// Null-prototype objects lack everything they do not own.
const events = Object.create(null);
function readEvent(target, name) { return name === "newListener" ? target.newListener : target.removeListener; }
for (let i = 0; i < 4; i++) {
  events["event" + i] = i;
  show("events", readEvent(events, "newListener") + " " + readEvent(events, "removeListener"));
}
events.newListener = "present";
show("events", readEvent(events, "newListener") + " " + readEvent(events, "removeListener"));
delete events.newListener;
Object.setPrototypeOf(events, { newListener: "inherited" });
show("events", readEvent(events, "newListener") + " " + readEvent(events, "removeListener"));
console.log(log.join("\n"));
