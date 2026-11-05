function patterns(input) {
    let {x, missing = x + 1, ...rest} = input;
    const [first, , third = missing, ...tail] = [x, 99, undefined, 8, 9];
    var old;
    { const x = 40; var {value: old = x + 2} = {}; }
    return function () { try { return [x, missing, rest.z, first, third, tail.join('-'), old].join('|'); } finally {} };
}
var p = patterns({x: 3, z: 7}); print(p());
p = patterns({x: 3, z: 7}); print(p());
p = patterns({x: 3, z: 7}); print(p());
function patternTDZ() { const [x = y, y = 1] = []; return x; }
try { patternTDZ(); } catch (e) { print(e instanceof ReferenceError); }
var closes = 0;
var iterable = {};
iterable[Symbol.iterator] = function () { return { next: function () { return {value: undefined, done: false}; }, return: function () { closes++; return {}; } }; };
function closePattern(it) { let [x = missingName] = it; return x; }
try { closePattern(iterable); } catch (e) { print(e instanceof ReferenceError); }
print(closes);
function patternAlias(a) { var alias = arguments; var [a] = [9]; return alias[0]; }
print(patternAlias(1));
print('tier0 pattern bindings ok');
