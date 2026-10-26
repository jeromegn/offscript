// Shared iterator consumption. Abrupt callbacks close the source iterator.
function __fsObject(value) { return value !== null && (typeof value === 'object' || typeof value === 'function'); }
function __fsEach(iterable, callback, method) {
  if (iterable === null || iterable === undefined) throw new TypeError('Expected an iterable');
  if (arguments.length < 3) method = iterable[Symbol.iterator];
  if (typeof method !== 'function') throw new TypeError('Expected an iterable');
  var iterator = __es.call0(method, iterable);
  if (!__fsObject(iterator)) throw new TypeError('Invalid iterator');
  var next = iterator.next;
  if (typeof next !== 'function') throw new TypeError('Invalid iterator next');
  while (true) {
    var step = __es.call0(next, iterator);
    if (!__fsObject(step)) throw new TypeError('Invalid iterator result');
    if (step.done) return;
    // Abrupt IteratorStepValue marks the record done; only failures in the
    // consumer callback require IteratorClose.
    var value = step.value;
    try { callback(value); }
    catch (error) {
      try { var close = iterator.return; if (close !== undefined && close !== null) __es.call0(close, iterator); } catch (ignored) {}
      throw error;
    }
  }
}
function __fsIterator(next) {
  var iterator = { next: next };
  iterator[Symbol.iterator] = function () { return this; };
  return iterator;
}
