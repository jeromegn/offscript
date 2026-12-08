import EventEmitter, { once, on, errorMonitor, captureRejectionSymbol, getEventListeners, addAbortListener, setMaxListeners, listenerCount } from 'node:events';
import E2 from 'events';
const out = []; const p = (...a) => out.push(a.map(x => typeof x === 'string' ? x : JSON.stringify(x)).join(' '));
p(EventEmitter === E2, EventEmitter.EventEmitter === EventEmitter, typeof EventEmitter.once, EventEmitter.defaultMaxListeners);
const e = new EventEmitter();
const log = [];
e.on('newListener', (n) => log.push('new:' + String(n)));
e.on('removeListener', (n) => log.push('rm:' + String(n)));
const a = () => log.push('a'); const b = () => log.push('b'); const c = () => log.push('c');
e.on('x', a); e.prependListener('x', b); e.once('x', c); e.prependOnceListener('x', () => log.push('d'));
p(e.listenerCount('x'), e.eventNames().map(String), e.listeners('x').length, e.rawListeners('x').map(f => typeof f.listener));
p(e.emit('x', 1), e.emit('x'), e.emit('nothing'));
e.off('x', a); p(e.listenerCount('x'));
e.removeAllListeners('x'); p(e.listenerCount('x'), e.eventNames().map(String));
p(log.join(','));
p(e.setMaxListeners(1) === e, e.getMaxListeners());
const w = []; process.on('warning', (x) => w.push(x.name + ':' + x.message));
e.on('y', a); e.on('y', b);
try { new EventEmitter().emit('error', new Error('boom')); } catch (err) { p('err', err.message); }
try { new EventEmitter().emit('error', 'str'); } catch (err) { p('err2', err.name, err.code, err.message); }
const em = new EventEmitter(); em.on(errorMonitor, (er) => p('monitor', er.message)); try { em.emit('error', new Error('m')); } catch (er) { p('thrown', er.message); }
const sym = Symbol('s'); const es = new EventEmitter(); es.on(sym, () => p('sym')); es.emit(sym); p(es.eventNames().length, typeof es.eventNames()[0]);
p(listenerCount(e, 'y'), getEventListeners(e, 'y').length);
class My extends EventEmitter {}; const my = new My(); my.once('q', function (v) { p('this', this === my, v); }); my.emit('q', 5); my.emit('q', 6);
// once()
const e2 = new EventEmitter();
setTimeout(() => e2.emit('done', 1, 2), 1);
const r1 = await once(e2, 'done'); p('once', r1);
setTimeout(() => e2.emit('error', new Error('bad')), 1);
try { await once(e2, 'done'); } catch (er) { p('once err', er.message); }
const ac = new AbortController();
setTimeout(() => ac.abort(), 1);
try { await once(e2, 'done', { signal: ac.signal }); } catch (er) { p('once abort', er.name, er.code); }
p('listeners after', e2.listenerCount('done'), e2.listenerCount('error'));
// on()
const e3 = new EventEmitter(); const ac2 = new AbortController();
setTimeout(() => { e3.emit('t', 1); e3.emit('t', 2); e3.emit('t', 3); }, 1);
const got = [];
try { for await (const [v] of on(e3, 't', { signal: ac2.signal })) { got.push(v); if (v === 3) ac2.abort(); } } catch (er) { p('on abort', er.name); }
p('on', got, e3.listenerCount('t'));
const e4 = new EventEmitter();
setTimeout(() => { e4.emit('t', 'a'); }, 1);
for await (const [v] of on(e4, 't')) { p('on break', v); break; }
p(e4.listenerCount('t'), e4.listenerCount('error'));
// captureRejections
const cr = new EventEmitter({ captureRejections: true });
cr.on('ev', async () => { throw new Error('rej'); });
const crErr = new Promise(res => cr.on('error', (er) => res(er.message)));
cr.emit('ev'); p('capture', await crErr);
const cr2 = new EventEmitter({ captureRejections: true });
cr2[captureRejectionSymbol] = (er, ev, ...args) => p('custom capture', er.message, ev, args);
cr2.on('z', async (x) => { throw new Error('rz'); }); cr2.emit('z', 9);
await new Promise(r => setTimeout(r, 5));
// addAbortListener
const ac3 = new AbortController(); const disp = addAbortListener(ac3.signal, () => p('aborted listener'));
p(typeof disp[Symbol.dispose]); ac3.abort();
const et = new EventTarget(); setMaxListeners(5, et);
p('warnings', w);
console.log(out.join('\n'));
