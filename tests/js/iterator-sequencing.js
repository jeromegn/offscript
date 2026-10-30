function check(value, label) { if (!value) throw new Error(label); }
function json(v) { return JSON.stringify(v); }
function* range(n, base) { for (var i = 0; i < n; i++) yield base + i; }

// Iterator.concat: values in order; empty; lengths.
check(json(Array.from(Iterator.concat(range(2, 0), [7, 8], range(1, 9)))) === '[0,1,7,8,9]', 'concat order');
check(Array.from(Iterator.concat()).length === 0, 'concat with no items');
check(Iterator.concat.length === 0 && Iterator.zip.length === 1 && Iterator.zipKeyed.length === 1, 'lengths');

// concat: return closes only the active inner iterator; later items are never opened.
var closed = [];
var opened = [];
function source(name) {
  return { [Symbol.iterator]() {
    opened.push(name);
    var i = 0;
    return { next() { return { done: false, value: i++ }; }, return() { closed.push(name); return {}; } };
  } };
}
var sequence = Iterator.concat(source('a'), source('b'));
sequence.next();
sequence.return();
check(json(opened) === '["a"]' && json(closed) === '["a"]', 'concat return closes active inner only');

var nonObject = false;
try { Iterator.concat(1); } catch (error) { nonObject = error instanceof TypeError; }
check(nonObject, 'concat rejects primitive items');
var noIterator = false;
try { Iterator.concat({}); } catch (error) { noIterator = error instanceof TypeError; }
check(noIterator, 'concat rejects items without @@iterator');

// zip shortest: finishing closes the other open iterators in reverse order.
var log = [];
function track(name, values) {
  var i = 0;
  return { next() { log.push('next ' + name); return i < values.length ? { done: false, value: values[i++] } : { done: true }; },
           return() { log.push('return ' + name); return {}; } };
}
var zipped = Iterator.zip([track('a', [1, 2]), track('b', [3]), track('c', [4, 5])]);
check(json(Array.from(zipped)) === '[[1,3,4]]', 'shortest yields the shortest length');
check(json(log) === '["next a","next b","next c","next a","next b","return c","return a"]', 'shortest closes open iterators in reverse');

// zip strict: a mismatch is a TypeError and closes the open iterators.
var strictLog = [];
var strictA = { next() { strictLog.push('a'); return { done: true }; }, return() { strictLog.push('unexpected a'); } };
var strictB = { next() { strictLog.push('b'); return { done: false, value: 1 }; }, return() { strictLog.push('return b'); return {}; } };
var strictThrown = false;
try { Iterator.zip([strictA, strictB], { mode: 'strict' }).next(); } catch (error) { strictThrown = error instanceof TypeError; }
check(strictThrown && json(strictLog) === '["a","b","return b"]', 'strict mismatch closes and throws');

// zip: a failing step closes the other open iterators and rethrows.
var failure = new Error('step');
var failLog = [];
var failing = { next() { throw failure; }, return() { failLog.push('unexpected'); } };
var other = { next() { return { done: false, value: 0 }; }, return() { failLog.push('return other'); return {}; } };
var caught = null;
try { Iterator.zip([failing, other]).next(); } catch (error) { caught = error; }
check(caught === failure && json(failLog) === '["return other"]', 'step failure closes others');

// zip longest: padding values; padding iterable closed when not exhausted.
check(json(Array.from(Iterator.zip([[1, 2, 3], [4]], { mode: 'longest', padding: ['x', 'y'] }))) === '[[1,4],[2,"y"],[3,"y"]]', 'longest padding values');
var padClosed = 0;
var padding = { [Symbol.iterator]() { return { next() { return { done: false, value: 0 }; }, return() { padClosed++; return {}; } }; } };
Iterator.zip([[1], [2], [3]], { mode: 'longest', padding });
check(padClosed === 1, 'unexhausted padding iterator is closed');
var noIterablePadding = false;
try { Iterator.zip([], { mode: 'longest', padding: {} }); } catch (error) { noIterablePadding = error instanceof TypeError; }
check(noIterablePadding, 'padding must be iterable');

// Options: mode and padding validation; padding is not read unless longest.
var badModes = [null, 'short', 'Longest', 123, {}];
for (var mode of badModes) {
  var thrown = false;
  try { Iterator.zip([], { mode: mode }); } catch (error) { thrown = error instanceof TypeError; }
  check(thrown, 'invalid mode ' + String(mode));
}
var paddingRead = false;
Iterator.zip([], { mode: 'shortest', get padding() { paddingRead = true; return 1; } });
check(!paddingRead, 'padding not read unless longest');
var stringMode = false;
try { Iterator.zip([], { mode: new String('shortest') }); } catch (error) { stringMode = error instanceof TypeError; }
check(stringMode, 'String wrapper mode rejected');
var nonIterables = false;
try { Iterator.zip(); } catch (error) { nonIterables = error instanceof TypeError; }
check(nonIterables, 'zip requires iterables');

// zipKeyed: keys in order, undefined and non-enumerable properties skipped, symbols included.
var symbol = Symbol('s');
var keyed = Array.from(Iterator.zipKeyed({ a: [1, 2], b: undefined, c: ['x', 'y'], [symbol]: [true, false] }));
check(keyed.length === 2 && json(Object.keys(keyed[0])) === '["a","c"]', 'zipKeyed keys');
check(keyed[0][symbol] === true && keyed[1][symbol] === false, 'zipKeyed symbol key');
check(Object.getPrototypeOf(keyed[0]) === null, 'zipKeyed results have a null prototype');
check(keyed[0] !== keyed[1], 'zipKeyed results are fresh');
var hidden = {};
Object.defineProperty(hidden, 'hidden', { value: [1], enumerable: false });
hidden.shown = [2];
check(json(Object.keys(Array.from(Iterator.zipKeyed(hidden))[0])) === '["shown"]', 'zipKeyed skips non-enumerable');
var keyedPad = Array.from(Iterator.zipKeyed({ a: [1], b: [9, 8] }, { mode: 'longest', padding: { a: 'P' } }));
check(keyedPad[1].a === 'P' && keyedPad[1].b === 8, 'zipKeyed longest padding');

// zipKeyed: a throwing property read closes the records collected so far, in reverse.
log.length = 0;
var source = {
  get a() { return track('first', [1]); },
  get b() { return track('second', [2]); },
  get c() { throw new Error('get c'); }
};
var readFailure = null;
try { Iterator.zipKeyed(source); } catch (error) { readFailure = error; }
check(readFailure !== null && readFailure.message === 'get c', 'zipKeyed read error is rethrown');
check(json(log) === '["return second","return first"]', 'zipKeyed read error closes in reverse');
