const has = Object.prototype.hasOwnProperty;
const enumerable = Object.prototype.propertyIsEnumerable;
function inspect(source, target) {
    const result = [];
    for (const key in source)
        result.push(key + "/" + has.call(target, key) + "/" + enumerable.call(target, key));
    return result.join(" ");
}
const source = {x: 1, y: 2, __proto__: {z: 3}};
const target = {y: 2, x: 1};
Object.defineProperty(target, "z", {get() { throw "unexpected getter"; }, configurable: true});
console.log(inspect(source, source));
console.log(inspect(source, target));
delete target.z;
delete target.x;
target["w".repeat(65)] = 4;
console.log(inspect(source, target));
target.x = 7;
console.log(inspect(source, target));
let mutations = 0;
function replace(object, key) {
    return has.call(object, (object = {}, mutations++, key));
}
console.log(replace({x: 1}, "x"), mutations);
function tdz() {
    let receiver = {x: 1};
    try { has.call(receiver, name); } catch (e) { return e.name; }
    const name = "x";
}
console.log(tdz());
function inherited(o) { return [typeof o.work, "work" in o].join("/"); }
const proto = {};
const child = Object.create(proto);
console.log(inherited(child));
proto.work = undefined;
console.log(inherited(child));
proto.work = function () {};
console.log(inherited(child));
delete proto.work;
console.log(inherited(child));

// A complete compact snapshot supplies slot-bearing strings. Keep a key
// across queries on a different layout, a missing key and a dictionary.
const flat = {x: 1, y: 2};
const reversed = {y: 1, x: 2};
console.log(inspect(flat, reversed));
let picked;
for (const key in flat) if (key === "y") picked = key;
const changed = {x: 1, z: 3};
console.log(has.call(changed, picked));
Object.defineProperty(changed, "y", {value: 4, configurable: true});
console.log(has.call(changed, picked), enumerable.call(changed, picked));
changed["w".repeat(65)] = 5;
delete changed.y;
console.log(has.call(changed, picked));
