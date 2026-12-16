'use strict';
// Calls of five to eight arguments (docs/wide-eight-slot-calls.md): the
// eight-slot frontend, eight-slot bodies with loops and self tail calls,
// guarded direct calls of a named eight-slot function, Function.prototype.call
// beyond the scalar slots, and a strict caller of a RegExp method.
function eq(actual, expected, label) {
    if (!Object.is(actual, expected)) throw new Error(label + ': ' + actual + ' != ' + expected);
}

function eight(a, b, c, d, e, f, g, h) {
    return [arguments.length, a, b, c, d, e, f, g, h].join(',');
}
console.log(eight(1, 2, 3, 4, 5));
console.log(eight(1, 2, 3, 4, 5, 6));
console.log(eight(1, 2, 3, 4, 5, 6, 7));
console.log(eight(1, 2, 3, 4, 5, 6, 7, 8));
console.log(eight(1, 2, 3, 4, 5, 6, 7, 8, 9));
console.log(eight(1, 2));

// Operands keep their evaluation order.
var order = [];
function note(v) { order.push(v); return v; }
eight(note(1), note(2), note(3), note(4), note(5), note(6), note(7), note(8));
console.log(order.join(''));

// A loop no longer keeps the vector ABI.
function sum7(a, b, c, d, e, f, g) {
    var total = 0;
    for (var i = 0; i < 100; i++) total += a + b + c + d + e + f + g;
    return total;
}
var s = 0;
for (var i = 0; i < 50; i++) s += sum7(1, 2, 3, 4, 5, 6, i);
console.log(s);

// Self tail calls of an eight-slot body, and plain self recursion.
function walk(n, a, b, c, d, e, f, acc) {
    if (n === 0) return acc + a + b + c + d + e + f;
    if (n % 3 === 0) return walk(n - 1, a, b, c, d, e, f);
    return walk(n - 1, a, b, c, d, e, f, (acc || 0) + 1);
}
console.log(walk(1000, 1, 1, 1, 1, 1, 1, 0));
function render(node, depth, a, b, c, d, e, out) {
    if (!Array.isArray(node)) return out + '<' + node + ':' + depth + (a + b + c + d + e) + '>';
    for (var k = 0; k < node.length; k++) out = render(node[k], depth + 1, a, b, c, d, e, out);
    return out;
}
console.log(render(['x', ['y', ['z']], 'w'], 0, 1, 2, 3, 4, 5, ''));

// A reassigned binding takes the generic call, mid recursion too.
function tree(n, a, b, c, d, e, f, g) {
    if (n === 0) return 'leaf' + (a + b + c + d + e + f + g);
    return tree(n - 1, a, b, c, d, e, f, g);
}
var original = tree;
console.log(tree(3, 1, 1, 1, 1, 1, 1, 1));
tree = function (n, a, b, c, d, e, f, g) { return 'replaced' + n + arguments.length; };
console.log(original(3, 1, 1, 1, 1, 1, 1, 1));
tree = original;
console.log(tree(2, 1, 2, 3, 4, 5, 6, 7));

// Error.stack keeps the frames of direct calls; overflow still throws.
function deep(n, a, b, c, d, e, f, g) {
    if (n === 0) return new Error('here').stack.split('\n').filter(function (l) { return l.indexOf('deep') >= 0; }).length;
    return 0 + deep(n - 1, a, b, c, d, e, f, g);
}
console.log(deep(3, 1, 2, 3, 4, 5, 6, 7) >= 4);
function forever(a, b, c, d, e, f, g, h) { return 1 + forever(a, b, c, d, e, f, g, h); }
try { forever(1, 2, 3, 4, 5, 6, 7, 8); console.log('no overflow'); }
catch (error) { console.log(error instanceof RangeError); }

// Constructors with 5..8 arguments.
function Point(a, b, c, d, e, f, g, h) {
    this.values = [a, b, c, d, e, f, g, h];
    this.count = arguments.length;
}
console.log(JSON.stringify(new Point(1, 2, 3, 4, 5)));
console.log(JSON.stringify(new Point(1, 2, 3, 4, 5, 6, 7)));
console.log(JSON.stringify(new Point(1, 2, 3, 4, 5, 6, 7, 8)));
class Box {
    constructor(a, b, c, d, e, f, g) { this.sum = a + b + c + d + e + f + g; }
}
console.log(new Box(1, 2, 3, 4, 5, 6, 7).sum);
var Bound = Point.bind(null, 'x');
console.log(JSON.stringify(new Bound(1, 2, 3, 4, 5, 6, 7)));

// Callees that are not ordinary functions.
var bound = eight.bind(null, 0);
console.log(bound(1, 2, 3, 4, 5, 6, 7));
var proxy = new Proxy(eight, { apply: function (t, self, args) { return 'proxy:' + args.length; } });
console.log(proxy(1, 2, 3, 4, 5, 6, 7, 8));
var arrow = (a, b, c, d, e, f, g) => a + g;
console.log(arrow(1, 2, 3, 4, 5, 6, 7));
var notCallable = {};
try { notCallable(1, 2, 3, 4, 5, 6, 7); } catch (error) { console.log(error instanceof TypeError); }
console.log(Math.max(1, 9, 3, 4, 5, 6, 7, 8));
console.log([].concat(1, 2, 3, 4, 5, 6, 7).length);

// A recursive arrow with eight parameters keeps its lexical receiver.
var lexical = {
    tag: 'T',
    run() {
        const f = (a, b, c, d, e, g, h, i) => this.tag + a + i + (a > 0 ? f(a - 1, b, c, d, e, g, h, i) : '');
        return f(2, 0, 0, 0, 0, 0, 0, 9);
    }
};
console.log(lexical.run());

// Function.prototype.call past the scalar slots, and its receiver.
function receiver(a, b, c, d, e, f, g) { return [this && this.tag, arguments.length, a, g].join(','); }
var o = { tag: 'o' };
console.log(receiver.call(o, 1, 2, 3, 4));
console.log(receiver.call(o, 1, 2, 3, 4, 5, 6));
console.log(receiver.call(o, 1, 2, 3, 4, 5, 6, 7));
console.log(eight.call(o, 1, 2, 3, 4, 5, 6, 7));

// Methods with seven arguments read their receiver.
var counter = { base: 10, add(a, b, c, d, e, f, g) { return this.base + a + b + c + d + e + f + g; } };
console.log(counter.add(1, 2, 3, 4, 5, 6, 7));

// A strict caller of a RegExp method whose lastIndex write fails gets the
// TypeError of Set(R, "lastIndex", v, true).
var generic = Object.create(Object.defineProperty({}, 'lastIndex', { value: 0, writable: false }));
generic.exec = function () { return null; };
generic.global = true;
generic.flags = 'g';
try {
    RegExp.prototype[Symbol.match].call(generic, 'abc');
    console.log('no error');
} catch (error) {
    console.log(error.constructor.name);
}
var re = /b/g;
console.log(re.test('abc'), re.lastIndex, /x/.test('abc'));
