// Spread, for-of, destructuring and call spread over Arrays take a fast path
// while %Array.prototype%[@@iterator] and %ArrayIteratorPrototype%.next are
// the intrinsics; each change below must be observed.
function show(label, value) { console.log(label + ': ' + JSON.stringify(value)); }
function f() { return Array.prototype.slice.call(arguments).join('|'); }
var a = [1, 'two', , 4];
show('spread', [...a, 5]);
show('call spread', f(...a, 'x'));
var out = []; for (var v of a) out.push(v); show('for-of', out);
var [p, q, ...rest] = a; show('destructure', [p, q, rest]);
show('empty', [...[], ...[]]);
show('numbers', [...[1.5, 2.5], ...new Array(2)]);

// An own @@iterator on one array is used for that array only.
var own = [1, 2, 3];
own[Symbol.iterator] = function* () { yield 'own'; };
show('own iterator', [...own, ...a.slice(0, 1)]);
// Another prototype.
var protoed = [7, 8];
Object.setPrototypeOf(protoed, Object.create(Array.prototype, { [Symbol.iterator]: { value: function* () { yield 'proto'; } } }));
show('other prototype', [...protoed]);
// A hole read through an indexed prototype property.
Array.prototype[1] = 'inherited';
show('inherited hole', [...[0, , 2]]);
delete Array.prototype[1];

// A getter on the iterator prototype's next runs once per GetIterator.
var nextReads = 0;
var ArrayIteratorPrototype = Object.getPrototypeOf([][Symbol.iterator]());
var originalNext = ArrayIteratorPrototype.next;
Object.defineProperty(ArrayIteratorPrototype, 'next', {
  configurable: true,
  get: function () { nextReads++; return originalNext; }
});
show('next getter', [[...[1, 2]], f(...[3]), nextReads]);
Object.defineProperty(ArrayIteratorPrototype, 'next', { value: originalNext, writable: true, configurable: true });

// Replacing next.
ArrayIteratorPrototype.next = function () {
  var r = originalNext.call(this);
  if (!r.done) r.value = typeof r.value === 'number' ? r.value * 10 : r.value;
  return r;
};
show('patched next', [...[1, 2]]);
var sum = 0; for (var n of [1, 2, 3]) sum += n; show('patched for-of', sum);
ArrayIteratorPrototype.next = originalNext;
show('restored next', [...[1, 2]]);

// Replacing Array.prototype[@@iterator].
var originalValues = Array.prototype[Symbol.iterator];
Array.prototype[Symbol.iterator] = function* () { yield 'replaced'; };
show('patched @@iterator', [...[1, 2]]);
var [only] = [9, 9]; show('patched destructure', only);
Array.prototype[Symbol.iterator] = originalValues;
show('restored @@iterator', [...[1, 2], ...'ab']);
delete Array.prototype[Symbol.iterator];
try { [...[1]]; show('deleted', 'no error'); } catch (e) { show('deleted', e.constructor.name); }
Array.prototype[Symbol.iterator] = originalValues;
show('re-added', [...[3, 4]]);
