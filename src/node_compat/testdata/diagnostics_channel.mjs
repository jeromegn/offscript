import dc from 'node:diagnostics_channel'; import dc2 from 'diagnostics_channel';
import { AsyncLocalStorage } from 'node:async_hooks';
const p = (...a) => console.log(a.map(x => JSON.stringify(x)).join(' '));
p('identity', dc === dc2, typeof dc.Channel, dc.channel('a') === dc.channel('a'), dc.channel(Symbol.for('s')) === dc.channel(Symbol.for('s')));
const ch = dc.channel('my-channel');
p('fresh', ch.name, ch.hasSubscribers, dc.hasSubscribers('my-channel'), ch instanceof dc.Channel);
const got = []; const sub = (msg, name) => got.push([msg, name]);
ch.subscribe(sub);
p('subscribed', ch.hasSubscribers, dc.hasSubscribers('my-channel'));
ch.publish({ a: 1 }); dc.channel('my-channel').publish('second');
p('published', got);
p('unsubscribe', ch.unsubscribe(sub), ch.unsubscribe(sub), ch.hasSubscribers);
ch.publish('dropped'); p('after unsubscribe', got.length);
const got2 = []; const s2 = (m, n) => got2.push([m, n]);
dc.subscribe('by-name', s2); dc.channel('by-name').publish(5);
p('module subscribe', got2, dc.unsubscribe('by-name', s2), dc.unsubscribe('by-name', s2), dc.hasSubscribers('by-name'));
p('errors', (() => { try { dc.channel(1); } catch (e) { return [e.name, e.code]; } })(), (() => { try { ch.subscribe(1); } catch (e) { return [e.name, e.code]; } })());
// bindStore / runStores.
const als = new AsyncLocalStorage(); const sc = dc.channel('stores');
sc.bindStore(als, (msg) => ({ wrapped: msg }));
const seen = [];
sc.subscribe((m) => seen.push(['sub', m, als.getStore()]));
const ret = sc.runStores({ id: 1 }, function (x) { seen.push(['fn', als.getStore(), this.t, x]); return 'ret'; }, { t: 'this' }, 'arg');
p('runStores', ret, seen, als.getStore());
p('hasSubscribers with store only', (() => { const c = dc.channel('only-store'); c.bindStore(new AsyncLocalStorage()); return c.hasSubscribers; })());
p('unbindStore', sc.unbindStore(als), sc.unbindStore(als), sc.runStores('x', () => als.getStore()));
const als2 = new AsyncLocalStorage(); const sc2 = dc.channel('stores2'); sc2.bindStore(als2);
p('bindStore identity', await sc2.runStores('direct', async () => { await null; return als2.getStore(); }));
// tracingChannel.
const tc = dc.tracingChannel('op');
p('tracing channels', tc.start.name, tc.end.name, tc.asyncStart.name, tc.asyncEnd.name, tc.error.name, tc.hasSubscribers);
const events = []; const handlers = {};
for (const k of ['start', 'end', 'asyncStart', 'asyncEnd', 'error']) handlers[k] = (ctx) => events.push(k + ':' + JSON.stringify(Object.keys(ctx).sort()) + (ctx.error ? ':' + ctx.error.message : '') + ('result' in ctx ? ':' + JSON.stringify(ctx.result) : ''));
tc.subscribe(handlers);
p('traceSync', tc.traceSync((a, b) => a + b, { name: 'sync' }, null, 2, 3), events.splice(0));
try { tc.traceSync(() => { throw new Error('sync fail'); }, { name: 's' }); } catch (e) { p('traceSync error', e.message, events.splice(0)); }
p('tracePromise', await tc.tracePromise(async (x) => x * 2, { name: 'p' }, null, 21), events.splice(0));
try { await tc.tracePromise(async () => { throw new Error('async fail'); }, { name: 'p2' }); } catch (e) { p('tracePromise error', e.message, events.splice(0)); }
const cbRes = await new Promise((r) => tc.traceCallback((x, cb) => setTimeout(() => cb(null, x + 1), 1), 1, { name: 'cb' }, null, 41, (err, v) => r([err, v])));
p('traceCallback', cbRes, events.splice(0));
const cbErr = await new Promise((r) => tc.traceCallback((cb) => setTimeout(() => cb(new Error('cb fail')), 1), 0, { name: 'cb2' }, null, (err) => r(err.message)));
p('traceCallback error', cbErr, events.splice(0));
tc.unsubscribe(handlers);
p('untraced', tc.hasSubscribers, tc.traceSync(() => 'plain'), events.length);
const tals = new AsyncLocalStorage(); const tc2 = dc.tracingChannel({ start: dc.channel('c.start'), end: dc.channel('c.end'), asyncStart: dc.channel('c.asyncStart'), asyncEnd: dc.channel('c.asyncEnd'), error: dc.channel('c.error') });
tc2.start.bindStore(tals, (ctx) => ctx.name);
p('tracing store', await tc2.tracePromise(async () => { await null; return tals.getStore(); }, { name: 'ctx-store' }), tals.getStore());
