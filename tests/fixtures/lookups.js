var checks = 0;
function eq(actual, expected) {
    checks++;
    if (actual !== expected) throw new Error("Lookup check " + checks + ": " + actual + " != " + expected);
}

// Identical names at different slots, then deletion/compaction and reinsertion.
var a = { first: 1, middle: 2, last: 3 };
var b = { last: 30, first: 10, middle: 20 };
for (var i = 0; i < 20; i++) { eq(a.last, 3); eq(b.last, 30); }
delete a.first;
eq(a.last, 3); eq(a.middle, 2); eq(a.first, undefined);
a.first = 4;
eq(a.first, 4); eq(a.last, 3);
delete a.last;
eq(a.last, undefined); a.last = 5; eq(a.last, 5);

// A cached slot must read the current descriptor and preserve getter effects.
var reads = 0, writes = 0;
Object.defineProperty(a, "last", {
    get: function () { reads++; return 40 + reads; },
    set: function (value) { writes += value; },
    configurable: true, enumerable: true
});
eq(a.last, 41); eq(a.last, 42); a.last = 7; eq(writes, 7);
Object.defineProperty(a, "last", { value: 99, writable: true, configurable: true });
eq(a.last, 99); a.last = 100; eq(a.last, 100);

// Misses are not cached: prototype mutations and shadowing remain observable.
var prototype = { inherited: 11 };
var child = Object.create(prototype);
eq(child.inherited, 11); eq(child.later, undefined);
prototype.later = 12; eq(child.later, 12);
child.inherited = 13; eq(child.inherited, 13); eq(prototype.inherited, 11);
delete child.inherited; eq(child.inherited, 11);
prototype.inherited = 14; eq(child.inherited, 14);

// UTF-16 keys, embedded zero, prefixes, empty names, and computed strings.
var text = {};
text["ab"] = 1; text["abc"] = 2; text["a\u0000b"] = 3;
text["λ"] = 4; text["你好"] = 5; text["\uD83D\uDE00"] = 6; text[""] = 7;
var parts = ["a", "b", "c", "\u0000", "你", "好", "😀"[0], "😀"[1]];
eq(text[parts[0] + parts[1]], 1); eq(text[parts[0] + parts[1] + parts[2]], 2);
eq(text[parts[0] + parts[3] + parts[1]], 3); eq(text["" + "λ"], 4);
eq(text[parts[4] + parts[5]], 5); eq(text[parts[6] + parts[7]], 6); eq(text[""], 7);
eq(text[parts[0] + parts[2]], undefined);

// Per-object interners may use the same integer ID for different dynamic names.
var x = {}, y = {};
var prefix = "computed-";
for (i = 0; i < 80; i++) { x[prefix + i] = i; y[prefix + (79 - i)] = 100 + i; }
for (i = 0; i < 80; i++) { eq(x[prefix + i], i); eq(y[prefix + i], 179 - i); }
delete x[prefix + 10]; eq(x[prefix + 10], undefined); eq(x[prefix + 79], 79);
x[prefix + 10] = 1000; eq(x[prefix + 10], 1000);
var keys = Object.keys(x); eq(keys.length, 80); eq(keys[79], prefix + 10);

// Reentrant getters change the cache's slot hint while a lookup is in flight.
var nested = { extra: 0, current: 8 };
var other = { current: 9 };
Object.defineProperty(nested, "probe", { get: function () { return other.current; } });
eq(nested.current, 8); eq(nested.probe, 9); eq(nested.current, 8);

// Dynamic global updates and lexical shadowing must not return stale cells.
var shared = 1;
function readGlobal() { return shared; }
function shadow(shared) { return function () { return shared; }; }
var readShadow = shadow(20);
for (i = 0; i < 20; i++) { shared = i; eq(readGlobal(), i); eq(readShadow(), 20); }
function argumentsBoundary(shared) { return arguments[0] + shared; }
eq(argumentsBoundary(6), 12); eq(readGlobal(), 19);
function forward() { return collect.apply(null, arguments); }
function collect() {
    var sum = 0;
    for (var j = 0; j < arguments.length; j++) sum += arguments[j];
    return sum;
}
var many = [];
for (i = 0; i < 40; i++) many.push(i);
eq(forward.apply(null, many), 780);
var accessOrder = "";
var arrayLike = { length: 2 };
Object.defineProperty(arrayLike, "0", { get: function () { accessOrder += "0"; return 10; } });
Object.defineProperty(arrayLike, "1", { get: function () { accessOrder += "1"; return 20; } });
eq(collect.apply(null, arrayLike), 30); eq(accessOrder, "01");
var missing = "created-" + "global";
eq(globalThis[missing], undefined); globalThis[missing] = 42; eq(globalThis[missing], 42);
delete globalThis[missing]; eq(globalThis[missing], undefined);
globalThis[missing] = 43; eq(globalThis[missing], 43);

var symbol = Symbol("lookup"); x[symbol] = 123; eq(x[symbol], 123);
eq(delete x[symbol], true); eq(x[symbol], undefined);
var getterCalls = 0;
Object.defineProperty(x, "removable", { get: function () { getterCalls++; return 1; }, configurable: true });
eq(delete x.removable, true); eq(getterCalls, 0);
Object.defineProperty(x, "fixed", { value: 1, configurable: false });
eq(delete x.fixed, false); eq(x.fixed, 1); eq(delete x.absent, true);
var array = [10, 20]; eq(delete array[0], true); eq(array[0], undefined); eq(array.length, 2);
eq(delete array.length, false); eq(delete "abc"[1], false); eq(delete "abc".length, false);
eq(delete (1 + 2), true);
var trace = "";
function receiver() { trace += "r"; return x; }
function key() { trace += "k"; return "ordered"; }
x.ordered = 1; eq(delete receiver()[key()], true); eq(trace, "rk"); eq(x.ordered, undefined);
print("lookups ok");
