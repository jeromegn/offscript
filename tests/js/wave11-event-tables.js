// EventEmitter's on and removeListener: the runtime's path for an event's only
// listener, and every state that must leave it for the JavaScript one.
// The plain script runner only checks compilation. With `run --node`, and in
// Node.js, it prints the lines in wave11-event-tables.node.stdout.
const builtin = typeof process === 'object' && process.getBuiltinModule;
if (builtin) {
  const EventEmitter = process.getBuiltinModule('events');
  const out = [];
  const log = (...parts) => out.push(parts.map(String).join(' '));
  const a = function a() { log('a', this.name, ...arguments); };
  const b = function b() { log('b', this.name, ...arguments); };
  const make = (name) => { const e = new EventEmitter(); e.name = name; return e; };
  const state = (e) => log(e.name, e._eventsCount, e.eventNames().map(String).join(','),
    e.eventNames().map((n) => e.listenerCount(n)).join(','));

  // Names of every kind, in order, and removal from every position.
  {
    const e = make('names');
    const names = ['finish', 'x' + 'y', String(12), '0', '__proto__', 'constructor', Symbol('s'), 'a b', ''];
    for (const n of names) log(e.on(n, a) === e);
    state(e);
    for (const n of names) e.emit(n, String(n));
    for (const n of [names[4], names[0], names[8], names[6]]) log(e.removeListener(n, a) === e);
    state(e);
    e.on('finish', b);
    state(e);
    for (const n of e.eventNames()) { e.off(n, a); e.off(n, b); }
    state(e);
  }
  // Removing the last listener replaces the table; the old one keeps its state.
  {
    const e = make('table');
    e.on('one', a);
    const table = e._events;
    log(Object.getPrototypeOf(table), Object.keys(table));
    e.removeListener('one', a);
    log(e._events === table, Object.keys(table), Object.getPrototypeOf(e._events), Object.keys(e._events));
    e.on('two', a).on('three', b);
    const both = e._events;
    e.removeListener('two', a);
    log(e._events === both, Object.keys(both));
  }
  // Other listeners, wrappers and strangers.
  {
    const e = make('several');
    e.on('t', a).on('t', b).prependListener('t', b);
    e.emit('t', 1);
    e.removeListener('t', b);
    e.emit('t', 2);
    e.removeListener('t', a).removeListener('t', a).removeListener('u', a);
    state(e);
    e.removeListener('t', b);
    e.once('w', a);
    e.removeListener('w', b);
    state(e);
    e.removeListener('w', a);
    state(e);
    e.once('w', a);
    e.emit('w', 3);
    e.emit('w', 4);
    state(e);
    const odd = function () {};
    let reads = 0;
    Object.defineProperty(odd, 'listener', { get() { reads++; return a; }, configurable: true });
    e.on('odd', odd);
    e.removeListener('odd', b);
    e.removeListener('odd', a);
    log('getter', reads);
    state(e);
  }
  // Listeners of the emitter's own events.
  {
    const e = make('meta');
    e.on('newListener', (n, f) => log('new', String(n), f === a, e.listenerCount(n)));
    e.on('removeListener', (n, f) => log('removed', String(n), f === a, e.listenerCount(n)));
    e.on('t', a).once('u', a);
    e.removeListener('t', a).removeListener('u', a);
    state(e);
  }
  // Bad listeners.
  for (const bad of [undefined, null, {}, 'x']) {
    const e = make('bad');
    for (const f of ['on', 'prependListener', 'once', 'removeListener']) {
      try { e[f]('t', bad); log('no error'); } catch (error) { log(f, error.code); }
    }
    state(e);
  }
  // Emitters whose state is not plain data.
  {
    const e = make('accessor');
    let count = 0, sets = 0;
    Object.defineProperty(e, '_eventsCount', { get() { return count; }, set(v) { sets++; count = v; }, configurable: true, enumerable: true });
    e.on('t', a).on('u', b).removeListener('t', a);
    log('sets', sets);
    state(e);
    const f = make('inherits');
    f._events = Object.create({ shared: b });
    f._eventsCount = 0;
    f.on('shared', a);
    log(typeof f._events.shared, Object.keys(f._events), f._eventsCount);
    const g = make('own');
    g._events = undefined;
    g.on('t', a);
    state(g);
    const h = Object.create(EventEmitter.prototype);
    h.name = 'bare';
    h.on('t', a);
    log(Object.keys(h));
    h.emit('t', 5);
    const self = make('self');
    Object.setPrototypeOf(self, null);
    self._events = self;
    EventEmitter.prototype.on.call(self, 'late', a);
    log(self._eventsCount, self.late === a, Object.keys(self).length);
    const frozen = make('frozen');
    frozen.on('t', a);
    Object.freeze(frozen._events);
    for (const f of [() => frozen.on('u', a), () => frozen.on('t', b)]) {
      try { f(); log('grew'); } catch (error) { log(error.constructor.name); }
    }
    const fraction = make('fraction');
    fraction._eventsCount = 0.5;
    fraction.on('t', a).on('u', a).removeListener('t', a);
    log(fraction._eventsCount, Object.keys(fraction._events));
  }
  // Many emitters of other shapes, and more events than a small table holds.
  {
    let total = 0;
    for (let i = 0; i < 300; i++) {
      const e = new EventEmitter();
      e['p' + (i % 7)] = i;
      for (let j = 0; j <= i % 90; j++) e.on('event' + j, a);
      for (let j = 0; j <= i % 90; j += 2) e.removeListener('event' + j, a);
      total += e._eventsCount * 1000 + e.eventNames().length;
    }
    log('total', total);
  }
  console.log(out.join('\n'));
}
