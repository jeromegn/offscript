// The native Array.prototype methods (Array_push and kin in vendor/jawsm/src/wasm.rs)
// work on dense storage only while nothing they skip is observable. Each case here
// checks a boundary of that: holes, inherited elements, frozen, sealed and
// non-extensible arrays, a read-only length, named properties, species, generic
// receivers and callbacks that change the array.
function eq(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}
function throwsType(f, label) {
  try { f(); } catch (e) { eq(e instanceof TypeError, true, label); return; }
  throw new Error(label + ': no TypeError');
}
function keys(a) { var out = []; for (var i = 0; i < a.length; i++) out.push(i in a ? String(a[i]) : '_'); return out.join(); }

// push, pop, shift, unshift, splice on plain arrays, holes kept as holes.
var a = [1, 2, 3];
eq(a.push(4, 5), 5, 'push'); eq(keys(a), '1,2,3,4,5', 'push elements');
eq(a.push(), 5, 'push nothing');
eq(a.pop(), 5, 'pop'); eq(a.length, 4, 'pop length');
eq([].pop(), undefined, 'pop empty');
eq(a.shift(), 1, 'shift'); eq(keys(a), '2,3,4', 'shift elements');
eq([].shift(), undefined, 'shift empty');
eq(a.unshift(0, 1), 5, 'unshift'); eq(keys(a), '0,1,2,3,4', 'unshift elements');
eq(a.unshift(), 5, 'unshift nothing');
var h = [1, , 3];
eq(h.shift(), 1, 'shift with hole'); eq(keys(h), '_,3', 'hole moved by shift');
h.unshift(9); eq(keys(h), '9,_,3', 'hole moved by unshift');
eq([, 1].pop(), 1, 'pop'); var ph = [1, ,]; eq(ph.pop(), undefined, 'pop hole'); eq(ph.length, 1, 'pop hole length');
var s = [0, 1, 2, 3, 4, 5];
eq(keys(s.splice(1, 2)), '1,2', 'splice delete'); eq(keys(s), '0,3,4,5', 'after delete');
eq(keys(s.splice(1, 0, 'a', 'b')), '', 'splice insert'); eq(keys(s), '0,a,b,3,4,5', 'after insert');
eq(keys(s.splice(-2, 1, 'x', 'y', 'z')), '4', 'splice negative start'); eq(keys(s), '0,a,b,3,x,y,z,5', 'after replace');
eq(keys(s.splice(6)), 'z,5', 'splice one argument'); eq(keys(s.splice()), '', 'splice no arguments');
eq(keys(s.splice(1, -1)), '', 'negative delete count'); eq(keys(s.splice(1, Infinity)), 'a,b,3,x,y', 'infinite delete count');
eq(keys(s), '0', 'after infinite delete');
var sh = [1, , 3, , 5]; eq(keys(sh.splice(1, 2)), '_,3', 'splice holes into result'); eq(keys(sh), '1,_,5', 'splice moves holes');
eq(keys([1, 2, 3].splice(NaN, 1.9)), '1', 'splice NaN start and fractional count');
eq(keys([1, 2, 3].slice(-2)), '2,3', 'slice negative'); eq(keys([1, , 3].slice(0, 5)), '1,_,3', 'slice holes');
eq(keys([1, 2, 3].slice(2, 1)), '', 'slice empty range');

// A queue keeps its order through many shifts and pushes.
var q = [], total = 0;
for (var i = 0; i < 300; i++) q.push(i);
for (var i = 0; i < 1000; i++) { var v = q.shift(); total += v; q.push(v); }
eq(q.length, 300, 'queue length'); eq(q[0], 1000 % 300, 'queue head');

// Inherited elements are seen through holes, and a setter on the prototype intercepts appends.
Array.prototype[1] = 'inherited';
var inh = [0, , 2];
eq(inh.map(function (x) { return x; })[1], 'inherited', 'map reads inherited element');
eq(inh.indexOf('inherited'), 1, 'indexOf reads inherited element');
eq(inh.includes('inherited'), true, 'includes reads inherited element');
eq(inh.slice().hasOwnProperty(1), true, 'slice copies inherited element');
eq(inh.shift(), 0, 'shift with inherited'); eq(inh.hasOwnProperty(0), true, 'shift copies inherited element');
delete Array.prototype[1];
var log = [];
Object.defineProperty(Array.prototype, 3, { set: function (v) { log.push(v); }, configurable: true });
var app = [0, 1, 2]; app.push('p');
eq(log.join(), 'p', 'push meets inherited setter'); eq(app.length, 4, 'push length with setter');
delete Array.prototype[3];

// Frozen, sealed, non-extensible arrays and a read-only length throw as the complete algorithms do.
var frozen = Object.freeze([1, 2, 3]);
throwsType(function () { frozen.push(4); }, 'push frozen');
throwsType(function () { frozen.pop(); }, 'pop frozen');
throwsType(function () { frozen.shift(); }, 'shift frozen');
throwsType(function () { frozen.unshift(0); }, 'unshift frozen');
throwsType(function () { frozen.splice(0, 1); }, 'splice frozen');
throwsType(function () { frozen.sort(); }, 'sort frozen');
eq(keys(frozen), '1,2,3', 'frozen unchanged');
var sealed = Object.seal([3, 1, 2]);
sealed.sort(); eq(keys(sealed), '1,2,3', 'sort sealed');
throwsType(function () { sealed.pop(); }, 'pop sealed');
var fixed = Object.preventExtensions([1]);
throwsType(function () { fixed.push(2); }, 'push non-extensible'); eq(fixed.length, 1, 'non-extensible length');
var readOnly = [1, 2];
Object.defineProperty(readOnly, 'length', { writable: false });
throwsType(function () { readOnly.push(3); }, 'push read-only length');
throwsType(function () { readOnly.pop(); }, 'pop read-only length');
eq(readOnly.length, 2, 'read-only length kept');

// Arrays with named properties keep them.
var named = [3, 1, 2]; named.tag = 'kept';
named.push(0); named.sort(); eq(keys(named) + named.tag, '0,1,2,3kept', 'named property');
eq(named.splice(0, 1)[0], 0, 'splice named'); eq(named.shift(), 1, 'shift named'); eq(named.tag, 'kept', 'tag kept');

// Callbacks: arguments, receiver, holes skipped, and changes to the array while iterating.
var seen = [];
[5, , 7].forEach(function (x, i, arr) { seen.push(x + '@' + i + ':' + (arr.length)); }, null);
eq(seen.join(), '5@0:3,7@2:3', 'forEach skips holes');
var receiver = {};
[1].forEach(function () { eq(this, receiver, 'thisArg'); }, receiver);
[1].forEach(function () { 'use strict'; eq(this, undefined, 'strict undefined this'); });
eq([1, , 3].find(function (x, i) { return i === 1; }), undefined, 'find visits holes');
eq([1, , 3].findIndex(function (x) { return x === undefined; }), 1, 'findIndex visits holes');
eq([1, 2, 3].findLast(function (x) { return x < 3; }), 2, 'findLast');
eq([1, 2, 3].findLastIndex(function (x) { return x > 5; }), -1, 'findLastIndex none');
var grow = [1, 2], visits = 0;
grow.forEach(function (x) { visits++; grow.push(x); });
eq(visits, 2, 'appended elements are not visited'); eq(grow.length, 4, 'appended');
var shrink = [1, 2, 3, 4], got = [];
shrink.forEach(function (x) { got.push(x); shrink.length = 2; });
eq(got.join(), '1,2', 'removed elements are not visited');
var mapped = [1, 2, 3, 4].map(function (x, i, arr) { if (i === 0) arr.pop(); return x * 10; });
eq(keys(mapped), '10,20,30,_', 'map keeps the original length');
var fill = [, , 3];
eq(fill.some(function (x, i) { if (i === 2) return false; return true; }), false, 'some skips holes');
fill = [0, , 2]; var filled = [];
fill.forEach(function (x, i) { if (i === 0) fill[1] = 'late'; filled.push(x); });
eq(filled.join(), '0,late,2', 'a hole filled during iteration is visited');
eq([1, 2, 3].filter(function (x) { return x !== 2; }).join(), '1,3', 'filter');
eq([true, 1, 'a'].every(function (x) { return x; }), true, 'every truthy');
eq(['', 0].some(function (x) { return x; }), false, 'some falsy');
eq([1, 2, 3].reduce(function (acc, x, i, arr) { return acc + x * i + arr.length; }, 0), 17, 'reduce');
eq([1, , 3].reduce(function (acc, x) { return acc + x; }), 4, 'reduce skips holes');
eq([, 'b', 'c'].reduceRight(function (acc, x) { return acc + x; }), 'cb', 'reduceRight');
throwsType(function () { [].reduce(function () {}); }, 'reduce empty');
throwsType(function () { [, ,].reduce(function () {}); }, 'reduce only holes');
throwsType(function () { [1].map(null); }, 'map non-callable');
throwsType(function () { [1].forEach({}); }, 'forEach non-callable');
var stopped = 0;
try { [1, 2, 3].forEach(function (x) { stopped++; if (x === 2) throw new RangeError('stop'); }); } catch (e) { eq(e instanceof RangeError, true, 'callback error'); }
eq(stopped, 2, 'iteration stops at the error');

// flatMap flattens one level of arrays (proxies of arrays too), skipping their holes.
eq(keys([1, 2].flatMap(function (x) { return [x, [x]]; })), '1,' + '1,2,2', 'flatMap one level');
eq([1].flatMap(function () { return [[1]]; })[0].length, 1, 'flatMap keeps nested arrays');
eq(keys([1].flatMap(function () { return [1, , 3]; })), '1,3', 'flatMap skips holes');
eq(keys([1].flatMap(function () { return new Proxy([7, 8], {}); })), '7,8', 'flatMap proxy');
eq(keys([1].flatMap(function () { return { length: 1, 0: 'x' }; })).length, 15, 'flatMap array-like is a value');
eq(keys([, 1].flatMap(function (x, i) { return i; })), '1', 'flatMap skips source holes');
eq([[1, [2, [3]]]].flat(Infinity).join(), '1,2,3', 'flat');

// concat copies arrays' storage, holes as holes, and leaves other values whole.
eq(keys([1, , 3].concat([4], 5, 'six', [[7]])), '1,_,3,4,5,six,7', 'concat');
eq([1].concat({ length: 1, 0: 'x' }).length, 2, 'concat object is a value');
var spreadable = { length: 2, 0: 'a', 1: 'b' }; spreadable[Symbol.isConcatSpreadable] = true;
eq([0].concat(spreadable).join(), '0,a,b', 'concat spreadable object');
var unspread = [1, 2]; unspread[Symbol.isConcatSpreadable] = false;
eq([0].concat(unspread).length, 2, 'concat unspreadable array');
Array.prototype[Symbol.isConcatSpreadable] = false;
eq([0].concat([1]).length, 2, 'concat with inherited isConcatSpreadable');
delete Array.prototype[Symbol.isConcatSpreadable];
eq([0].concat([1]).length, 2, 'concat restored');

// reverse swaps cells, holes included; fill stores into holes and clamps its bounds.
eq(keys([1, 2, , 4, 5].reverse()), '5,4,_,2,1', 'reverse');
eq(keys([1].reverse()) + keys([].reverse()), '1', 'reverse short');
eq(keys(new Array(3).fill(0)), '0,0,0', 'fill holes');
eq(keys([1, 2, 3, 4].fill(9, 1, -1)), '1,9,9,4', 'fill range');
eq(keys([1, 2].fill(9, 5)), '1,2', 'fill past the end');
throwsType(function () { Object.freeze([1]).fill(0); }, 'fill frozen');
eq(keys(Object.seal([1, 2]).fill(3)), '3,3', 'fill sealed');
Array.prototype[0] = 'p'; var rev = [, 1]; rev.reverse(); eq(rev.hasOwnProperty(1) && rev[1] === 'p', true, 'reverse inherited'); delete Array.prototype[0];

// Species: subclasses and constructors other than Array take the complete algorithm.
class List extends Array {}
var list = List.from([1, 2, 3]);
eq(list.map(function (x) { return x; }) instanceof List, true, 'species map');
eq(list.filter(function () { return true; }) instanceof List, true, 'species filter');
eq(list.slice(1) instanceof List, true, 'species slice');
eq(list.splice(0, 1) instanceof List, true, 'species splice');
var custom = [1, 2]; custom.constructor = { [Symbol.species]: function (n) { return { length: n, made: true }; } };
eq(custom.map(function (x) { return x; }).made, true, 'constructor species');

// Generic receivers.
var like = { length: 2, 0: 'a', 1: 'b' };
eq(Array.prototype.push.call(like, 'c'), 3, 'generic push'); eq(like[2], 'c', 'generic push element');
eq(Array.prototype.pop.call(like), 'c', 'generic pop');
eq(Array.prototype.shift.call(like), 'a', 'generic shift'); eq(like[0], 'b', 'generic shift moves');
eq(Array.prototype.map.call('ab', function (c) { return c + c; }).join(), 'aa,bb', 'map string');
eq(Array.prototype.indexOf.call({ length: 3, 2: NaN, 1: 0 }, 0), 1, 'generic indexOf');
var proxied = new Proxy([3, 1, 2], {});
eq(proxied.push(0), 4, 'proxy push'); proxied.sort(); eq(proxied.join(), '0,1,2,3', 'proxy sort');

// sort: comparator results, undefined and holes last, stability, comparator changes to the array.
var nums = []; for (var i = 0; i < 100; i++) nums.push((i * 37) % 100);
nums.sort(function (x, y) { return x - y; });
for (var i = 0; i < 100; i++) eq(nums[i], i, 'sort numbers');
eq(['b', 'a', 'c', 'B'].sort().join(), 'B,a,b,c', 'default sort strings');
eq([3, 20, 100].sort().join(), '100,20,3', 'default sort numbers');
var mixed = [3, undefined, , 1, 2]; mixed.sort(function (x, y) { return x - y; });
eq(keys(mixed), '1,2,3,undefined,_', 'undefined and holes last'); eq(4 in mixed, false, 'hole at the end');
var records = []; for (var i = 0; i < 40; i++) records.push({ key: i % 3, order: i });
records.sort(function (x, y) { return x.key - y.key; });
for (var i = 1; i < 40; i++) {
  if (records[i - 1].key === records[i].key) eq(records[i - 1].order < records[i].order, true, 'stable');
}
eq([2, 1].sort(function () { return NaN; }).join(), '2,1', 'NaN compares equal');
eq([1, 2, 3].sort(function (x, y) { return { valueOf: function () { return y - x; } }; }).join(), '3,2,1', 'comparator object result');
var changing = [3, 2, 1];
changing.sort(function (x, y) { changing.push(9); return x - y; });
eq(changing.slice(0, 3).join(), '1,2,3', 'comparator pushes');
var shrinking = [3, 2, 1];
shrinking.sort(function (x, y) { shrinking.length = 0; return x - y; });
eq(shrinking.join(), '1,2,3', 'comparator shrinks: values written back');
var freezing = [3, 2, 1];
throwsType(function () { freezing.sort(function (x, y) { Object.freeze(freezing); return x - y; }); }, 'comparator freezes');
var sym = [Symbol('a'), Symbol('b')];
throwsType(function () { sym.sort(); }, 'default sort of symbols');
eq([{ toString: function () { return 'b'; } }, 'a'].sort().join(), 'a,b', 'default sort converts objects');
throwsType(function () { [1, 2].sort(null); }, 'sort null comparator');

// indexOf and includes on dense storage.
eq([1, 2, 3].indexOf(3), 2, 'indexOf'); eq([1, 2, 3].indexOf(3, -1), 2, 'indexOf from');
eq([NaN].indexOf(NaN), -1, 'indexOf NaN'); eq([NaN].includes(NaN), true, 'includes NaN');
eq([0].indexOf(-0), 0, 'indexOf -0'); eq(['a', 'b'].indexOf('b'), 1, 'indexOf string');
eq([1, , 3].indexOf(undefined), -1, 'indexOf skips holes'); eq([1, , 3].includes(undefined), true, 'includes reads holes');
eq([1, 2, 3].includes(1, 1), false, 'includes from');
var shrinkFrom = [1, 2, 3];
eq(shrinkFrom.includes(undefined, { valueOf: function () { shrinkFrom.length = 1; return 0; } }), true, 'includes past a shortened length');
var objectKey = {}; eq([1, objectKey].indexOf(objectKey), 1, 'indexOf object');

// The methods are native built-ins with their specified names and lengths.
eq(Array.prototype.push.name + Array.prototype.push.length, 'push1', 'push name');
eq(Array.prototype.findLastIndex.name, 'findLastIndex', 'findLastIndex name');
throwsType(function () { new Array.prototype.map(function () {}); }, 'not a constructor');
eq(Object.getOwnPropertyDescriptor(Array.prototype, 'map').enumerable, false, 'not enumerable');
print('array dense methods ok');
