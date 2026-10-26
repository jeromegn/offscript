function eq(actual, expected) {
    if (actual !== expected) throw new Error(actual + ' != ' + expected);
}
var a = {}, b = {}, first = Symbol('first'), second = Symbol('second');
eq(a[first], undefined); eq(b[first], undefined);
a[first] = 1; b[first] = 2; a[second] = 3;
eq(a[first], 1); eq(b[first], 2); eq(b[second], undefined);
delete a[first]; eq(a[first], undefined); eq(b[first], 2);
a[first] = 4; eq(a[first], 4); eq(a[second], 3);

// Computed names absent from the static name table need per-object interners.
var prefix = 'computed-metadata-';
for (var i = 0; i < 40; i++) {
    a[prefix + i] = i;
    b[prefix + (39 - i)] = 100 + i;
}
for (i = 0; i < 40; i++) {
    eq(a[prefix + i], i); eq(b[prefix + i], 139 - i);
}
delete a[prefix + 7]; eq(a[prefix + 7], undefined); eq(b[prefix + 7], 132);
a[prefix + 7] = 70; eq(a[prefix + 7], 70);
eq(Object.keys(a).length, 40);

// Empty clones must be able to grow each kind of storage independently.
var empty = {};
var { ...emptyCopy } = empty;
emptyCopy.named = 8; emptyCopy[first] = 9; emptyCopy[prefix + 99] = 10;
eq(empty.named, undefined); eq(empty[first], undefined);
eq(empty[prefix + 99], undefined); eq(emptyCopy.named, 8);
eq(emptyCopy[first], 9); eq(emptyCopy[prefix + 99], 10);

// Copying a nonempty interner must terminate and retain its IDs. Descriptor
// containers are independent, while object values keep their ordinary alias.
var shared = { value: 11 };
a.fixed = 5; a.shared = shared;
var { fixed, ...copy } = a;
eq(fixed, 5); eq(copy.fixed, undefined); eq(a.fixed, 5);
eq(copy[prefix + 7], 70); eq(copy[first], 4); eq(copy[second], 3);
copy[prefix + 7] = 700; copy[first] = 40;
eq(a[prefix + 7], 70); eq(a[first], 4);
copy[prefix + 80] = 80; eq(a[prefix + 80], undefined);
a[prefix + 81] = 81; eq(copy[prefix + 81], undefined);
eq(copy.shared, shared); copy.shared.value = 12; eq(a.shared.value, 12);
delete copy[second]; eq(copy[second], undefined); eq(a[second], 3);

// Literal capacity must not change evaluation order, duplicate names, or
// subsequent growth beyond the original number of definitions.
var trace = '';
function key() { trace += 'k'; return 'duplicate'; }
function value(n) { trace += n; return n; }
var literal = { first: value(1), duplicate: value(2), [key()]: value(3), last: value(4) };
eq(trace, '12k34'); eq(literal.duplicate, 3); eq(Object.keys(literal).length, 3);
literal.extra = 5; literal.again = 6; literal.third = 7;
eq(literal.first, 1); eq(literal.last, 4); eq(literal.third, 7);
var array = [];
array[first] = 8; array.named = 9; array[prefix + 123] = 10;
eq(array.length, 0); eq(array[first], 8); eq(array.named, 9); eq(array[prefix + 123], 10);
var keyObject = {};
keyObject[Symbol.toPrimitive] = function (hint) { eq(hint, 'string'); return first; };
b[keyObject] = 42; eq(b[keyObject], 42); eq(b[first], 42);
print('object metadata ok');
