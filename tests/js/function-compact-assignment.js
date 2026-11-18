function make() {
    return function decorated(x) { return x + 1; };
}
function decorate(f) {
    f.rank = 1;
    f.group = 2;
    f.rank = 3;
    return f;
}
const f = decorate(make());
console.log(f(4), Object.keys(f).join(","), f.rank, f.group);
console.log(f.name, f.length, f.prototype.constructor === f);
console.log(JSON.stringify(Object.getOwnPropertyDescriptor(f, "rank")));
const setter = [];
Object.defineProperty(Function.prototype, "rank", {
    configurable: true,
    set(value) { setter.push(this.name + ":" + value); }
});
const g = decorate(make());
console.log(setter.join(","), Object.hasOwn(g, "rank"), g.group);
console.log(f.rank);
delete Function.prototype.rank;
f.rank = 4;
Object.preventExtensions(f);
f.group = 5;
f.extra = 6;
console.log(f.rank, f.group, Object.hasOwn(f, "extra"));
function strictName(value) { "use strict"; value.name = "changed"; }
try { strictName(g); } catch (e) { console.log(e.name); }
Object.defineProperty(g, "rank", { get() { return 9; }, configurable: true });
g.rank = 10;
console.log(g.rank, delete g.rank, Object.hasOwn(g, "rank"));
const proxy = new Proxy({}, {
    set(target, key, value, receiver) {
        console.log(key, value, receiver === g);
        return true;
    }
});
Object.setPrototypeOf(g, proxy);
g.rank = 11;
console.log(Object.hasOwn(g, "rank"));

const inherited = make();
Object.defineProperty(Object.prototype, "category", {
    value: 17,
    configurable: true
});
inherited.category = 22;
console.log(inherited.category, Object.hasOwn(inherited, "category"));
delete Object.prototype.category;
inherited.category = 23;
console.log(inherited.category, Object.hasOwn(inherited, "category"));

const oldParent = Object.getPrototypeOf(Function.prototype);
const changedParent = {};
Object.defineProperty(changedParent, "badge", {
    set(value) { console.log(this.name, value); }
});
Object.setPrototypeOf(Function.prototype, changedParent);
inherited.badge = 9;
console.log(Object.hasOwn(inherited, "badge"));
Object.setPrototypeOf(Function.prototype, oldParent);
