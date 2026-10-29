function check(value, label) { if (!value) throw new Error(label); }
function isConstructor(value) {
  try { Reflect.construct(String, [], value); return true; } catch (error) { return false; }
}

// Promise.resolve gives the capability executor to a custom constructor. The
// executor is a built-in: length 2, no prototype, and no [[Construct]].
var executor;
function NotPromise(fn) { executor = fn; fn(function () {}, function () {}); }
Promise.resolve.call(NotPromise);
check(typeof executor === 'function', 'capability executor is passed to the constructor');
check(executor.length === 2, 'capability executor has length 2');
check(executor.name === '', 'capability executor has an empty name');
check(!Object.prototype.hasOwnProperty.call(executor, 'prototype'), 'capability executor has no prototype');
check(!isConstructor(executor), 'capability executor is not a constructor');
var executorThrows = false;
try { new executor(); } catch (error) { executorThrows = error instanceof TypeError; }
check(executorThrows, 'new on the capability executor throws TypeError');

// Promise.all gives each resolve element function to then; it is a built-in
// with length 1, an empty name, and no [[Construct]].
var element;
var thenable = { then: function (fulfill) { element = fulfill; } };
function NotPromiseAll(fn) { fn(function () {}, function () {}); }
NotPromiseAll.resolve = function (value) { return value; };
Promise.all.call(NotPromiseAll, [thenable]);
check(typeof element === 'function', 'resolve element function is passed to then');
check(element.length === 1 && element.name === '', 'resolve element function metadata');
check(!Object.prototype.hasOwnProperty.call(element, 'prototype'), 'resolve element function has no prototype');
check(!isConstructor(element), 'resolve element function is not a constructor');

// Ordinary combinator results are unchanged.
Promise.all([1, Promise.resolve(2)]).then(function (values) {
  check(values.length === 2 && values[0] === 1 && values[1] === 2, 'Promise.all values');
});
