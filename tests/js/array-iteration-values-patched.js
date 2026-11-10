// Array spread, call spread and destructuring see a replaced
// Array.prototype[Symbol.iterator] after running on the fast path.
function show(label, value) { console.log(label + ': ' + JSON.stringify(value)); }
function f() { return arguments.length; }
show('before', [[...[1, 2]], f(...[1, 2, 3])]);
var originalValues = Array.prototype[Symbol.iterator];
Array.prototype[Symbol.iterator] = function* () { yield 'replaced'; };
show('patched spread', [...[1, 2]]);
show('patched call spread', f(...[1, 2, 3]));
var [only, second] = [9, 9]; show('patched destructure', [only, second]);
var seen = []; for (var v of [1, 2]) seen.push(v); show('patched for-of', seen);
show('arguments keep their own iterator', (function () { return [...arguments]; })(1, 2));
Array.prototype[Symbol.iterator] = originalValues;
show('restored', [...[1, 2], ...'ab']);
