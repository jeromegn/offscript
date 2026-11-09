// Runtime Number guards must leave both primitives and conversion order intact.
function add(a, b) { return a + b; }
function same(actual, expected, name) {
    if (!Object.is(actual, expected)) throw new Error(name + ': ' + actual);
}
var inputs = [0, -0, 1, -1, 1.5, -1.5, 65537, 1e100, Infinity, -Infinity, NaN];
var holder = { left: 0, right: 0 };
for (var i = 0; i < inputs.length; i++) {
    for (var j = 0; j < inputs.length; j++) {
        holder.left = inputs[i]; holder.right = inputs[j];
        same(add(holder.left, holder.right), inputs[i] + inputs[j], 'number pair');
    }
}
same(add(-0, -0), -0, 'negative zero');
same(add(-0, 0), 0, 'positive zero');
var original = 65537;
var alias = original;
same(add(original, 1), 65538, 'addition');
same(alias, 65537, 'immutable box');
var reused = add(original, 0);
same(add(reused, 1), 65538, 'reuse then add');
same(original, 65537, 'reused operand remains immutable');
same(add(9007199254740992, 1), 9007199254740992, 'rounded unchanged result');
same(add(Infinity, 1), Infinity, 'unchanged infinity');
same(add(-0, Number.MIN_VALUE), Number.MIN_VALUE, 'changed subnormal');
same(add('x', 2), 'x2', 'left string');
same(add(2, 'x'), '2x', 'right string');
same(add(null, true), 1, 'primitive conversion');
same(add(undefined, 1), NaN, 'undefined');
same(add(123n, 456n), 579n, 'bigint');
var order = [];
var left = { valueOf: function () { order.push('L'); return 7; } };
var right = { valueOf: function () { order.push('R'); return 8; } };
same(add(left, right), 15, 'objects');
same(order.join(''), 'LR', 'numeric conversion order');
order = [];
left.valueOf = function () { order.push('L'); return 'x'; };
same(add(left, right), 'x8', 'string object');
same(order.join(''), 'LR', 'string conversion order');
var threw = false;
try { add(1, 2n); } catch (e) { threw = e instanceof TypeError; }
if (!threw) throw new Error('mixed bigint');
order = [];
left.valueOf = function () { order.push('L'); throw new Error('stop'); };
try { add(left, right); } catch (e) { same(e.message, 'stop', 'first error'); }
same(order.join(''), 'L', 'error order');
print('runtime add guards ok');
