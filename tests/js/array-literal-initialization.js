function eq(actual, expected, label) {
    if (actual !== expected) throw new Error('array-literal-initialization: ' + label);
}

var marker = { kept: true };
function literals() {
    return [
        [], [marker], [marker, marker], [marker, marker, marker],
        [marker, marker, marker, marker],
        [marker, marker, marker, marker, marker],
        [marker, marker, marker, marker, marker, marker],
        [marker, marker, marker, marker, marker, marker, marker],
        [marker, marker, marker, marker, marker, marker, marker, marker],
        [marker, marker, marker, marker, marker, marker, marker, marker, marker],
        [marker, marker, marker, marker, marker, marker, marker, marker, marker, marker]
    ];
}

var first = literals();
var second = literals();
for (var n = 0; n < first.length; n++) {
    var a = first[n];
    eq(a.length, n, 'initial length');
    eq(Object.keys(a).length, n, 'no spare own properties');
    eq(n in a, false, 'no element beyond length');
    for (var i = 0; i < n; i++) eq(a[i], marker, 'initial identity');
    for (var i = 0; i < 12; i++) {
        var value = { index: i };
        eq(a.push(value), n + i + 1, 'append length');
        eq(a[n + i], value, 'append identity');
    }
    eq(second[n].length, n, 'independent backing');
    a.length = n;
    a.length = n + 12;
    for (var i = n; i < a.length; i++) {
        eq(i in a, false, 'truncated values stay holes');
        eq(a[i], undefined, 'truncated values cleared');
    }
    a[n + 11] = marker;
    eq(a[n + 11], marker, 'store after regrowth');
    eq(Object.keys(a).length, n + 1, 'regrowth owns only assigned values');
}

var holes = [marker, , marker, , , marker, , , , marker];
eq(holes.length, 10, 'elision length');
eq(Object.keys(holes).join(','), '0,2,5,9', 'elisions remain holes');
holes.push(marker, marker);
eq(Object.keys(holes).join(','), '0,2,5,9,10,11', 'append across backing boundary');
holes.length = 2;
holes.length = 12;
eq(Object.keys(holes).join(','), '0', 'shrink removes old references');

// Element expressions keep their order, partial arrays stay unreachable on a
// throw, and nested literals keep independent storage and reference identity.
var order = [];
function element(index) { order.push(index); return { index: index }; }
var evaluated = [element(1), , element(2), [element(3)], element(4)];
eq(order.join(','), '1,2,3,4', 'evaluation order');
eq(evaluated[0].index, 1, 'first evaluated value');
eq(evaluated[3][0].index, 3, 'nested evaluated value');
eq(1 in evaluated, false, 'evaluated elision');
function fail() { throw marker; }
try { [element(5), fail(), element(6)]; } catch (error) { eq(error, marker, 'throw identity'); }
eq(order.join(','), '1,2,3,4,5', 'abrupt evaluation order');

// The iterator fallback and the size cutoff keep the same hole semantics.
var spread = [marker, ...holes, marker];
eq(1 in spread, true, 'spread reads holes as undefined');
eq(spread[0], marker, 'spread prefix');
eq(spread[spread.length - 1], marker, 'spread suffix');
var large = [marker, , marker, , marker, , marker, , marker, , marker, , marker, , marker, , marker];
eq(large.length, 17, 'large fallback length');
eq(Object.keys(large).length, 9, 'large fallback holes');

function* suspended() { return [yield 1, , yield 2, marker]; }
var iterator = suspended();
eq(iterator.next().value, 1, 'first suspension');
eq(iterator.next('first').value, 2, 'second suspension');
var completed = iterator.next('second');
eq(completed.done, true, 'completed generator');
eq(completed.value[0], 'first', 'first value survives suspension');
eq(completed.value[2], 'second', 'second value survives suspension');
eq(completed.value[3], marker, 'reference after suspension');
eq(1 in completed.value, false, 'hole after suspension');
print('array literal initialization ok');
