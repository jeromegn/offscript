// Array spread of Arrays: holes, numeric storage, appends after other
// elements, patched iterators and inherited elements.
var out = [];
var a = [1, 2, 3];
var objs = [{ v: 1 }, { v: 2 }];
out.push(JSON.stringify([...a, 4, ...a]), [...objs, ...objs].length, [...objs][1] === objs[1]);
var holes = [1, , 3];
holes.length = 5;
var spread = [...holes];
out.push(spread.length, 1 in spread, spread[1] === undefined, 4 in spread, JSON.stringify(spread));
var floats = [1.5, 2.5];
floats[4] = 3.5;
out.push(JSON.stringify([0, ...floats]), [...floats].length);
out.push([...[]].length, JSON.stringify([...'ab', ...[], ...[7]]));
var big = [];
for (var i = 0; i < 1000; i++) big.push(i);
var two = [...big, ...big];
out.push(two.length, two[999], two[1000], two[1999]);
// Inherited elements fill holes through the prototype chain.
Array.prototype[1] = 'inherited';
out.push(JSON.stringify([...[0, , 2]]));
delete Array.prototype[1];
out.push(JSON.stringify([...[0, , 2]]));
// A patched array iterator next is honored.
var proto = Object.getPrototypeOf([][Symbol.iterator]());
var originalNext = proto.next, calls = 0;
proto.next = function () { calls++; return originalNext.call(this); };
out.push(JSON.stringify([...[5, 6]]), calls);
proto.next = originalNext;
// A patched Symbol.iterator on one array.
var custom = [1, 2, 3];
custom[Symbol.iterator] = function* () { yield 'x'; yield 'y'; };
out.push(JSON.stringify([...custom]));
// Subclass instances and arrays with named properties.
class MyArray extends Array {}
var mine = MyArray.from([1, 2]);
var named = [1, 2]; named.extra = 'e';
out.push(JSON.stringify([...mine]), JSON.stringify([...named]));
// Spread into calls and partition-style accumulation.
function sum() { var s = 0; for (var i = 0; i < arguments.length; i++) s += arguments[i]; return s; }
out.push(sum(...a, ...a));
var parts = [1, 2, 3, 4, 5, 6].reduce(function (acc, x) { return x % 2 ? [[...acc[0], x], acc[1]] : [acc[0], [...acc[1], x]]; }, [[], []]);
out.push(JSON.stringify(parts));
print(out.join(' '));
