// Shared iterator consumption. Abrupt callbacks close the source iterator.
function __fsObject(value) { return value !== null && (typeof value === 'object' || typeof value === 'function'); }
function __fsEach(iterable, callback, method) {
  if (iterable === null || iterable === undefined) throw new TypeError('Expected an iterable');
  if (arguments.length < 3) method = iterable[Symbol.iterator];
  if (typeof method !== 'function') throw new TypeError('Expected an iterable');
  var iterator = method.call(iterable);
  if (!__fsObject(iterator)) throw new TypeError('Invalid iterator');
  var next = iterator.next;
  if (typeof next !== 'function') throw new TypeError('Invalid iterator next');
  while (true) {
    var step = next.call(iterator);
    if (!__fsObject(step)) throw new TypeError('Invalid iterator result');
    if (step.done) return;
    try { callback(step.value); }
    catch (error) {
      try { var close = iterator.return; if (close !== undefined && close !== null) close.call(iterator); } catch (ignored) {}
      throw error;
    }
  }
}
function __fsIterator(next) {
  var iterator = { next: next };
  iterator[Symbol.iterator] = function () { return this; };
  return iterator;
}
