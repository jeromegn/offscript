function check(value, label) { if (!value) throw new Error(label); }
function* range(n) { for (var i = 0; i < n; i++) yield i; }

check(range(4).reduce(function (a, b) { return a + b; }) === 6, 'reduce without initial value');
check(range(4).reduce(function (a, b, c) { return a + b + c * 100; }, 10) === 616, 'reduce with initial value and counter');
check(Iterator.prototype.reduce.length === 1, 'reduce length');
var emptyReduce = false;
try { range(0).reduce(function (a) { return a; }); } catch (error) { emptyReduce = error instanceof TypeError; }
check(emptyReduce, 'reduce of empty iterator without initial value throws TypeError');

var seen = [];
check(range(3).forEach(function (v, i) { seen.push(v + ':' + i); }) === undefined, 'forEach returns undefined');
check(seen.join(',') === '0:0,1:1,2:2', 'forEach values and indexes');

check(range(5).some(function (x) { return x === 3; }) === true, 'some finds match');
check(range(2).some(function (x) { return x === 9; }) === false, 'some without match');
check(range(5).find(function (x) { return x > 2; }) === 3, 'find returns value');
check(range(2).find(function (x) { return x > 9; }) === undefined, 'find without match');

var closed = 0;
var counting = {
  __proto__: Iterator.prototype,
  i: 0,
  next: function () { return { done: false, value: this.i++ }; },
  return: function () { closed++; return {}; }
};
check(counting.some(function (x) { return x === 2; }) === true, 'some match returns true');
check(closed === 1, 'some closes the iterator on match');
closed = 0;
counting.i = 0;
check(counting.find(function (x) { return x === 1; }) === 1, 'find match returns value');
check(closed === 1, 'find closes the iterator on match');

closed = 0;
var throwing = false;
try { range(3).forEach(function () { throw new RangeError('callback'); }); }
catch (error) { throwing = error instanceof RangeError; }
check(throwing, 'forEach propagates callback error');
var callbackClose = { __proto__: Iterator.prototype, next: function () { return { done: false, value: 1 }; }, return: function () { closed++; return {}; } };
closed = 0;
try { callbackClose.reduce(function () { throw new RangeError('callback'); }, 0); } catch (error) {}
check(closed === 1, 'callback error closes the iterator');

var nonCallable = { __proto__: Iterator.prototype, next: function () { throw new Error('next read'); }, return: function () { closed++; return {}; } };
closed = 0;
try { nonCallable.some(1); } catch (error) { check(error instanceof TypeError, 'non-callable predicate is TypeError'); }
check(closed === 1, 'non-callable predicate closes the iterator');

var disposeCalls = 0;
var disposable = { __proto__: Iterator.prototype, next: function () { return { done: true }; }, return: function () { disposeCalls++; return 5; } };
check(disposable[Symbol.dispose]() === undefined, 'dispose returns undefined');
check(disposeCalls === 1, 'dispose calls return and ignores its result');
check(Iterator.prototype[Symbol.dispose].name === '[Symbol.dispose]', 'dispose name');
check(Iterator.prototype[Symbol.dispose].length === 0, 'dispose length');
var plain = { __proto__: Iterator.prototype, next: function () { return { done: true }; } };
check(plain[Symbol.dispose]() === undefined, 'dispose without return method');
