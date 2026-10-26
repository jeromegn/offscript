function eq(actual, expected) {
    if (actual !== expected) throw new Error(actual + ' != ' + expected);
}
var root = { tag: 10, value: 3, method: function () { return this.value; } };
var leaf = root;
for (var i = 0; i < 512; i++) leaf = Object.create(leaf);
leaf.value = 7;
eq(leaf.tag, 10); eq(leaf.method(), 7); eq(root.method(), 3);
eq(leaf.missing, undefined);
root.missing = 12; eq(leaf.missing, 12);
leaf.tag = undefined; eq(leaf.tag, undefined);
delete leaf.tag; eq(leaf.tag, 10);
root.tag = 14; eq(leaf.tag, 14);

var calls = 0;
Object.defineProperty(root, 'computed', { configurable: true, get: function () {
    calls++; root.tag++; this.value++; return this.value + 1;
}});
eq(leaf.computed, 9); eq(calls, 1); eq(leaf.tag, 15);
Object.defineProperty(leaf, 'computed', { value: undefined, configurable: true });
eq(leaf.computed, undefined); eq(calls, 1);
delete leaf.computed; eq(leaf.computed, 10); eq(calls, 2); eq(leaf.tag, 16);

// Walks can pass through another internal runtime kind before an ordinary object.
function bridge() {}
bridge.own = 30;
var functionPrototype = Object.getPrototypeOf(bridge);
functionPrototype.walkTag = 14; functionPrototype.walkMethod = root.method;
var mixed = Object.create(bridge); mixed.value = 40;
eq(mixed.own, 30); eq(mixed.walkTag, 14); eq(mixed.walkMethod(), 40);
bridge.own = 31; eq(mixed.own, 31);
delete bridge.own; eq(mixed.own, undefined);
delete functionPrototype.walkTag; delete functionPrototype.walkMethod;
var array = [1, 2, 3]; array.extra = 42;
var arrayChild = Object.create(array);
eq(arrayChild.length, 3); eq(arrayChild.extra, 42);
array.push(4); eq(arrayChild.length, 4); eq(arrayChild.missing, undefined);
eq('abc'.length, 3); eq(typeof (42).toString, 'function');
var bare = Object.create(null); bare.value = 9;
eq(bare.value, 9); eq(bare.missing, undefined); eq(bare.toString, undefined);
print('property walk ok');
