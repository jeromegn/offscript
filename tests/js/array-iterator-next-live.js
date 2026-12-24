// GetIterator reads `next` after it calls @@iterator, so a change made by that
// call counts, and one made after the read does not. Iterators from values()
// keep the pinned state alive while `next` is patched.
function show(label, value) { console.log(label + ': ' + JSON.stringify(value)); }
var proto = Object.getPrototypeOf([][Symbol.iterator]());
var next = proto.next, log = [];
function patched() { log.push('patched'); return next.call(this); }
show('plain', [[...[1, 2]], [...[3, 4].values()], [...['a'].entries()], [...['a', 'b'].keys()]]);

var patching = { [Symbol.iterator]: function () { proto.next = patched; return [1, 2].values(); } };
show('patched in @@iterator', [[...patching], log.length]); log = [];
proto.next = next;
show('restored', [[...[5].values()], log.length]);

// Patched in the body: this loop keeps the method it read.
var seen = [];
for (var v of [1, 2, 3].values()) { seen.push(v); proto.next = patched; }
show('patched in the body', [seen, log.length]);
show('next loop', [[...[1].values()], log.length]); log = [];
proto.next = next;

// The same around a suspended generator.
function* outer() { yield* [1, 2].values(); yield* [3, 4].values(); }
var g = outer(), got = [g.next().value];
proto.next = patched;
got.push(g.next().value, log.length, g.next().value, log.length);
proto.next = next;
got.push(g.next().value, g.next().done, log.length);
show('generator', got); log = [];

// An accessor is read once per iterator, with the iterator as receiver.
var gets = 0, receiver, iterator = [1, 2].values();
Object.defineProperty(proto, 'next', { configurable: true, get: function () { gets++; receiver = this; return next; } });
show('getter', [[...iterator], gets, receiver === iterator]);
Object.defineProperty(proto, 'next', { configurable: true, writable: true, value: next });
show('getter replaced', [[...[6].values()], gets]);

// Own properties and other prototypes of one iterator.
var own = [1, 2].values(); own.next = function () { return { done: true }; };
var moved = [1, 2].values(); Object.setPrototypeOf(moved, { next: function () { return { done: true }; }, [Symbol.iterator]: function () { return this; } });
var below = [1, 2].values(); Object.setPrototypeOf(below, Object.create(proto));
var proxied = [1, 2].values(), traps = [];
Object.setPrototypeOf(proxied, new Proxy(proto, { get: function (t, k, r) { if (k === 'next') traps.push(k); return Reflect.get(t, k, r); } }));
show('one iterator', [[...own], [...moved], [...below], [...proxied], traps]);

// Only Array.prototype[@@iterator] changes: `next` is unaffected.
var values = Array.prototype[Symbol.iterator];
var held = [7, 8].values();
Array.prototype[Symbol.iterator] = function* () { yield 'replaced'; };
show('@@iterator patched', [Array.from(held), [...[1]], [...[9].values()]]);
Array.prototype[Symbol.iterator] = values;

// Keys added around `next`, then its deletion and return.
proto.extra = 1; delete proto.extra;
show('key added', [...[1].values()]);
delete proto.next;
var error; try { [...[1].values()]; } catch (e) { error = e.name; }
show('deleted', error);
proto.next = next;
show('added back', [[...[1].values()], [...[2]]]);
