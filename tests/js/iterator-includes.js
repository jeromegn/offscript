function check(value, label) { if (!value) throw new Error(label); }
function* range(n) { for (var i = 0; i < n; i++) yield i; }
check(Iterator.prototype.includes.length === 1, 'includes length');
check([4, 5, 6, 7].values().includes(4) === true, 'includes match');
check([4, 5, 6, 7].values().includes(8) === false, 'includes miss');
check([4, 5, 6, 7].values().includes(4, undefined) === true, 'undefined skip is zero');
check([4, 5, 6, 7].values().includes(4, 1) === false, 'skipped element is not compared');
check([4, 5, 6, 7].values().includes(5, 1) === true, 'element after skip matches');
check([4, 5, 6, 7].values().includes(7, 3) === true, 'last element after skip');
check([4, 5, 6, 7].values().includes(7, 4) === false, 'skip past last element');
check([4, 5, 6, 7].values().includes(7, -0) === true, 'negative zero skip is zero');
check(range(5).includes(1, Infinity) === false, 'Infinity skips everything');
check([NaN].values().includes(NaN) === true, 'SameValueZero NaN');
check([0].values().includes(-0) === true, 'SameValueZero zeroes');

var closed = 0;
var counting = {
  __proto__: Iterator.prototype,
  i: 0,
  next: function () { return { done: false, value: ++this.i }; },
  return: function () { closed++; return {}; }
};
check(counting.includes(5) === true, 'match returns true');
check(closed === 1 && counting.i === 5, 'match closes after consuming');

function assertTypeErrorAndClosed(skip, label) {
  var closedNow = false;
  var it = {
    __proto__: Iterator.prototype,
    get next() { throw new Error('next read'); },
    return: function () { closedNow = true; return {}; }
  };
  var threw = false;
  try { it.includes(0, skip); } catch (error) { threw = error instanceof TypeError; }
  check(threw && closedNow, label);
}
assertTypeErrorAndClosed(NaN, 'NaN skip');
assertTypeErrorAndClosed(0.1, 'fractional skip');
assertTypeErrorAndClosed(-0.1, 'negative fractional skip');
assertTypeErrorAndClosed('1', 'string skip is not coerced');
assertTypeErrorAndClosed(null, 'null skip');

function assertRangeErrorAndClosed(skip, label) {
  var closedNow = false;
  var it = {
    __proto__: Iterator.prototype,
    get next() { throw new Error('next read'); },
    return: function () { closedNow = true; return {}; }
  };
  var threw = false;
  try { it.includes(0, skip); } catch (error) { threw = error instanceof RangeError; }
  check(threw && closedNow, label);
}
assertRangeErrorAndClosed(-2, 'negative skip');
assertRangeErrorAndClosed(-Infinity, 'negative infinity skip');
assertRangeErrorAndClosed(Number.MAX_SAFE_INTEGER + 1, 'too large skip');

var valueOfCalled = false;
var noCoercion = { __proto__: Iterator.prototype, get next() { throw new Error('next read'); }, return: function () { return {}; } };
try { noCoercion.includes(0, { valueOf: function () { valueOfCalled = true; return 0; } }); } catch (error) {}
check(valueOfCalled === false, 'skip is not coerced with valueOf');

var effects = [];
try {
  Iterator.prototype.includes.call({
    get next() { effects.push('get next'); return function () { return { done: true }; }; },
    return: function () { effects.push('return'); return {}; }
  }, 0, NaN);
} catch (error) {}
check(effects.join(',') === 'return', 'validation precedes reading next');
