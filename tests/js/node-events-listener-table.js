// EventEmitter keeps listeners in a public null-prototype table and reads
// optional entries (newListener, removeListener) from it on every change.
// Those reads usually miss; they must still see each mutation.
// The plain script runner only checks compilation. The CLI test runs this.
const builtin = typeof process === 'object' && process.getBuiltinModule;
if (builtin) {
  const assert = process.getBuiltinModule('node:assert');
  const EventEmitter = process.getBuiltinModule('node:events');
  const names = (e) => Reflect.ownKeys(e._events).map(String).join();
  const noop = () => {};

  for (let round = 0; round < 3; round++) {
    // Warm the absent reads with several table layouts, and symbol names.
    for (let i = 0; i < 40; i++) {
      const e = new EventEmitter(), key = Symbol('k');
      for (let j = 0; j <= i % 6; j++) e.on('event' + j, noop);
      e.on(key, noop);
      assert.strictEqual(e.listenerCount(key), 1);
      for (let j = 0; j <= i % 6; j++) e.off('event' + j, noop);
      e.off(key, noop);
      assert.strictEqual(names(e), '');
      assert.strictEqual(Object.getPrototypeOf(e._events), null);
    }

    // newListener runs before the add, and once() reports the original.
    const log = [], e = new EventEmitter();
    const first = () => log.push('first'), second = () => log.push('second');
    e.on('a', noop);
    e.on('newListener', (type, fn) => log.push('+' + String(type) + e.listenerCount(type) + (fn === first)));
    e.once('b', first);
    e.on('removeListener', (type, fn) => log.push('-' + String(type) + e.listenerCount(type) + (fn === first)));
    e.on('b', second);
    e.emit('b'); e.emit('b');
    e.off('b', second);
    e.removeAllListeners('newListener');
    e.on('c', noop); e.off('c', noop);
    e.removeAllListeners('removeListener');
    e.off('a', noop);
    assert.strictEqual(log.join(' '), '+b0true +removeListener0false +b1false -b1false first second second ' +
      '-b0false -newListener0false -c0false');
    assert.deepStrictEqual(e.eventNames(), []);

    // A newListener handler that replaces the table is followed.
    const swap = new EventEmitter();
    swap.on('newListener', () => { swap._events = Object.create(null); swap._eventsCount = 0; });
    swap.on('x', noop);
    assert.strictEqual(names(swap), 'x');

    // Entries written straight to the table, and a table with a prototype.
    const raw = new EventEmitter(), seen = [];
    raw.on('y', noop);
    raw._events.newListener = (type) => seen.push(type);
    raw.on('z', noop);
    delete raw._events.newListener;
    raw.on('z2', noop);
    Object.setPrototypeOf(raw._events, { newListener: (type) => seen.push('proto ' + type) });
    raw.on('z3', noop);
    Object.setPrototypeOf(raw._events, null);
    raw.on('z4', noop);
    assert.strictEqual(seen.join(), 'z,proto z3');

    // Listeners changed during emission affect the next one only.
    const live = new EventEmitter(), order = [];
    const late = () => order.push('late'), gone = () => order.push('gone');
    live.on('t', () => { order.push('head'); live.off('t', gone); live.on('t', late); });
    live.on('t', gone);
    live.once('t', () => order.push('once'));
    live.emit('t'); order.push('|'); live.off('t', late); live.emit('t');
    assert.strictEqual(order.join(' '), 'head gone once | head');

    // Object.prototype is not on the table's chain; ordinary names are events.
    Object.prototype.newListener = () => { throw new Error('inherited'); };
    try {
      const plain = new EventEmitter();
      assert.strictEqual(plain.emit('toString'), false);
      plain.once('constructor', noop);
      assert.strictEqual(plain.emit('constructor'), true);
      assert.strictEqual(plain.emit('constructor'), false);
    } finally { delete Object.prototype.newListener; }

    // An alias of a method, and an overridden emit.
    class Custom extends EventEmitter { emit(type, ...args) { log.push('emit ' + type); return super.emit(type, ...args); } }
    const custom = new Custom(), { on, removeListener } = EventEmitter.prototype;
    log.length = 0;
    custom._events.newListener = noop; custom._events.removeListener = noop; custom._eventsCount += 2;
    on.call(custom, 'q', noop); removeListener.call(custom, 'q', noop);
    assert.strictEqual(log.join(), 'emit newListener,emit removeListener');
  }
  console.log('ok');
}
