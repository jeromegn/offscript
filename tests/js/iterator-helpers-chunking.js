function check(value, label) { if (!value) throw new Error(label); }
function* range(n) { for (var i = 0; i < n; i++) yield i; }
function json(v) { return JSON.stringify(v); }

check(json(Array.from(range(5).chunks(2))) === '[[0,1],[2,3],[4]]', 'chunks with remainder');
check(json(Array.from(range(4).chunks(2))) === '[[0,1],[2,3]]', 'chunks evenly divisible');
check(Iterator.prototype.chunks.length === 1 && Iterator.prototype.windows.length === 1, 'size lengths');
var chunks = Array.from(range(4).chunks(2));
check(chunks[0] !== chunks[1], 'chunks are distinct arrays');

check(json(Array.from(range(4).windows(2))) === '[[0,1],[1,2],[2,3]]', 'windows sliding');
check(json(Array.from(range(3).windows(5))) === '[]', 'windows only-full default');
check(json(Array.from(range(3).windows(5, 'only-full'))) === '[]', 'explicit only-full');
check(json(Array.from(range(3).windows(5, 'allow-partial'))) === '[[0,1,2]]', 'allow-partial short input');
check(json(Array.from(range(4).windows(2, 'allow-partial'))) === '[[0,1],[1,2],[2,3]]', 'allow-partial full input');

function assertThrowsAndClosed(ctor, action, label) {
  var closed = false;
  var it = {
    __proto__: Iterator.prototype,
    get next() { throw new Error('next read'); },
    return: function () { closed = true; return {}; }
  };
  var threw = false;
  try { action(it); } catch (error) { threw = error instanceof ctor; }
  check(threw && closed, label);
}
assertThrowsAndClosed(TypeError, function (it) { it.chunks(); }, 'chunks undefined');
assertThrowsAndClosed(TypeError, function (it) { it.chunks('1'); }, 'chunks string');
assertThrowsAndClosed(TypeError, function (it) { it.chunks(1.5); }, 'chunks fractional');
assertThrowsAndClosed(TypeError, function (it) { it.chunks(Infinity); }, 'chunks Infinity');
assertThrowsAndClosed(RangeError, function (it) { it.chunks(0); }, 'chunks zero');
assertThrowsAndClosed(RangeError, function (it) { it.chunks(2 ** 32); }, 'chunks too large');
assertThrowsAndClosed(TypeError, function (it) { it.windows(NaN); }, 'windows NaN');
assertThrowsAndClosed(RangeError, function (it) { it.windows(-1); }, 'windows negative');
assertThrowsAndClosed(TypeError, function (it) { it.windows(1, 0); }, 'windows numeric remainder');
assertThrowsAndClosed(TypeError, function (it) { it.windows(1, 'something else'); }, 'windows unknown remainder');

var valueOfCalled = false;
try { range(1).chunks({ valueOf: function () { valueOfCalled = true; return 1; } }); } catch (error) {}
check(valueOfCalled === false, 'chunk size is not coerced');

var outerClosed = 0;
var source = { __proto__: Iterator.prototype, i: 0, next: function () { return { done: false, value: this.i++ }; }, return: function () { outerClosed++; return {}; } };
var helper = source.chunks(2);
helper.next();
helper.return();
check(outerClosed === 1, 'chunks return closes underlying');
check(helper.next().done === true, 'chunks helper completed after return');

var proto = Object.getPrototypeOf(range(1).chunks(1));
check(proto === Object.getPrototypeOf(range(1).map(function (x) { return x; })), 'chunks uses Iterator Helper prototype');
check(Object.prototype.toString.call(range(1).windows(1)) === '[object Iterator Helper]', 'windows toStringTag');

check(json(Array.from(range(4).flatMap(function (v) { return [v, v]; }))) === '[0,0,1,1,2,2,3,3]', 'flatMap arrays');
var innerIterator = { __proto__: Iterator.prototype, next: function () { return { done: false, value: 'x' }; } };
var innerClosed = 0;
innerIterator.return = function () { innerClosed++; return {}; };
var closedOuter = 0;
var outer = { __proto__: Iterator.prototype, i: 0, next: function () { return { done: false, value: this.i++ }; }, return: function () { closedOuter++; return {}; } };
var flat = outer.flatMap(function () { return innerIterator; });
check(flat.next().value === 'x', 'flatMap yields inner values');
flat.return();
check(innerClosed === 1 && closedOuter === 1, 'flatMap return closes inner then outer');

var stringRejected = false;
try { range(1).flatMap(function () { return 'ab'; }).next(); } catch (error) { stringRejected = error instanceof TypeError; }
check(stringRejected, 'flatMap does not flatten strings');

var mapperClosed = 0;
var failing = { __proto__: Iterator.prototype, next: function () { return { done: false, value: 1 }; }, return: function () { mapperClosed++; return {}; } };
var thrown = false;
try { failing.flatMap(function () { throw new RangeError('mapper'); }).next(); } catch (error) { thrown = error instanceof RangeError; }
check(thrown && mapperClosed === 1, 'flatMap mapper error closes outer');

var nonCallableClosed = 0;
var nonCallable = { __proto__: Iterator.prototype, get next() { throw new Error('next read'); }, return: function () { nonCallableClosed++; return {}; } };
try { nonCallable.flatMap(1); } catch (error) {}
check(nonCallableClosed === 1, 'flatMap non-callable mapper closes');

// Helpers must not write globals: a user global named `result` survives windows.
var result = 'kept';
var globalWindowed = range(3).windows(2);
globalWindowed.next();
check(result === 'kept', 'windows does not write user globals');
