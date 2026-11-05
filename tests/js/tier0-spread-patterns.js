function eq(actual, expected) {
    if (actual !== expected) throw new Error('expected ' + expected + ', got ' + actual);
}
var trace = '';
function sequence() {
    var item = 0;
    var result = {};
    result[Symbol.iterator] = function () {
        trace += 'I';
        return {
            next: function () { trace += 'N'; return { value: ++item, done: item > 3 }; },
            return: function () { trace += 'C'; return {}; }
        };
    };
    return result;
}
function spread() {
    var values = [0, ...sequence(), , 5, ...'ab'];
    eq(values.length, 8); eq(4 in values, false);
    var object = { before: 1, ...null, ...{x: 2}, ...'ab', x: 4 };
    eq(object[0] + object[1] + object.x, 'ab4');
    var receiver = { x: 10, add: function (a, b, c) { return this.x + a + b + c; } };
    eq(receiver.add(...[1, 2], 3), 16);
    function Pair(x, y) { this.value = x + y; }
    eq(new Pair(...[2, 4]).value, 6);
    eq(receiver?.add?.(...[2, 3], 4), 19);
}
function rest(a, ...values) { a = 7; return arguments[0] + ':' + values.join(','); }
function nestedRest(...[a, ...b]) { return a + ':' + b.join(','); }
function bindingPatterns(source) {
    let [a, b = 8, ...tail] = source;
    const {x: {value = 9}, y = 4, ...others} = {x: {}, z: 5};
    return a + ':' + b + ':' + tail.join(',') + ':' + value + ':' + y + ':' + others.z;
}
function assignments() {
    var a, b, rest, key = { toString: function () { trace += 'K'; return 'x'; } };
    var source = { x: undefined, y: 3 };
    var original = ({[key]: a} = source);
    if (a === undefined) a = 7;
    ({x: b, ...rest} = source);
    eq(original, source); eq(a, 7); eq(rest.y, 3); eq('x' in rest, false);
    [a, b = 9, ...rest] = [1, undefined, 3, 4];
    eq(a + ':' + b + ':' + rest.join(','), '1:9:3,4');
    var target = {};
    [target[(trace += 'L', 'x')]] = sequence();
    eq(target.x, 1);
}
function parameters({x = 3} = {}, [y, ...tail] = [4, 5], z = x + y) {
    return x + ':' + y + ':' + tail.join(',') + ':' + z;
}
function closing() {
    let [x] = sequence();
    return x;
}
function abruptPattern() {
    try { let [x = (function () { throw 'default'; })()] = [undefined]; }
    catch ({length}) { return length; }
}
function elision() {
    var it = {};
    it[Symbol.iterator] = function () {
        return {
            next: function () { return { done: false, get value() { throw 'elision value'; } }; },
            return: function () { trace += 'C'; return {}; }
        };
    };
    let [,] = it;
}
for (var round = 0; round < 3; round++) {
    trace = ''; spread(); eq(trace, 'INNNN');
    eq(rest(1, 2, 3), '1:2,3'); eq(nestedRest(1, 2, 3), '1:2,3');
    eq(bindingPatterns([1, undefined, 3, 4]), '1:8:3,4:9:4:5');
    trace = ''; assignments(); eq(trace, 'KILNC');
    eq(parameters(), '3:4:5:7'); eq(parameters({x: 2}, [6], 9), '2:6::9');
    trace = ''; eq(closing(), 1); eq(trace, 'INC');
    eq(abruptPattern(), 7); trace = ''; elision(); eq(trace, 'C');
}
print('tier0 spread patterns ok');
