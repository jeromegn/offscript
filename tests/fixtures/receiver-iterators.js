function eq(actual, expected) { if (actual !== expected) throw new Error('iterator receiver mismatch'); }
var iterator = { i: 0, next: function () {
    eq(this, iterator);
    if (this.i === 3) return { done: true };
    return { done: false, value: this.i++ };
} };
var iterable = {};
iterable[Symbol.iterator] = function () { eq(this, iterable); iterator.i = 0; return iterator; };
var array = Array.from(iterable);
eq(array.length, 3); eq(array[0], 0); eq(array[2], 2);
var total = 0;
for (var value of iterable) total += value;
eq(total, 3);
var chars = Array.from('xy'); eq(chars.length, 2); eq(chars[0], 'x'); eq(chars[1], 'y');
print('iterator receivers ok');
