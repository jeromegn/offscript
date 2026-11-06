function same(actual, expected) {
    if (actual !== expected) throw new Error(actual + ' !== ' + expected);
}
function compare(x) {
    return [x == null, null != x, x === null, null !== x,
            x === undefined, undefined !== x, x === true, false !== x].join(',');
}
for (var i = 0; i < 5; i++) {
    same(compare(null), 'true,false,true,false,false,true,false,true');
    same(compare(undefined), 'true,false,false,true,true,false,false,true');
    same(compare(false), 'false,true,false,true,false,true,false,false');
    same(compare(true), 'false,true,false,true,false,true,true,true');
    same(compare(0), 'false,true,false,true,false,true,false,true');
    same(compare({ valueOf: function () { throw new Error('unexpected coercion'); } }),
         'false,true,false,true,false,true,false,true');
}
function shadow(undefined, x) { return x === undefined; }
for (var i = 0; i < 5; i++) same(shadow(3, 3), true);
var evaluations = 0;
function value() { evaluations++; return null; }
function once() { return value() == null && null === value(); }
for (var i = 0; i < 5; i++) same(once(), true);
same(evaluations, 10);
function* suspended() {
    return [(yield 'left') == null, null !== (yield 'right'), (yield 'boolean') === false];
}
for (var i = 0; i < 5; i++) {
    var g = suspended();
    same(g.next().value, 'left');
    same(g.next(undefined).value, 'right');
    same(g.next({}).value, 'boolean');
    same(g.next(false).value.join(','), 'true,true,true');
}
print('immediate comparisons ok');
