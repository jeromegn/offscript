import ah from 'node:async_hooks'; import ah2 from 'async_hooks';
import { AsyncLocalStorage, AsyncResource } from 'node:async_hooks';
import { setTimeout as sleep, setImmediate as immediate } from 'node:timers/promises';
import { EventEmitter } from 'node:events';
const p = (...a) => console.log(a.map(x => JSON.stringify(x)).join(' '));
p('identity', ah === ah2, ah.AsyncLocalStorage === AsyncLocalStorage, typeof ah.executionAsyncId, typeof ah.createHook, typeof ah.executionAsyncResource);
const als = new AsyncLocalStorage();
p('outside', als.getStore());
// Interleaved requests through every scheduling primitive.
async function request(id, delay) {
  const seen = [];
  const mark = (where) => seen.push(where + '=' + als.getStore());
  await sleep(delay); mark('await sleep');
  await Promise.resolve(); mark('await');
  await new Promise((r) => Promise.resolve().then(() => { mark('then'); r(); }));
  await Promise.all([1, 2].map(async (n) => { await sleep(n); mark('all' + n); }));
  await new Promise((r) => queueMicrotask(() => { mark('microtask'); r(); }));
  await new Promise((r) => process.nextTick(() => { mark('nextTick'); r(); }));
  await new Promise((r) => setTimeout(() => { mark('setTimeout'); r(); }, delay));
  await new Promise((r) => { let n = 0; const iv = setInterval(() => { mark('interval' + n); if (++n === 2) { clearInterval(iv); r(); } }, 1); });
  await new Promise((r) => setImmediate(() => { mark('setImmediate'); r(); }));
  await immediate(); mark('timers/promises');
  const ee = new EventEmitter(); const done = new Promise((r) => ee.on('x', () => { mark('emitter'); r(); })); setTimeout(() => ee.emit('x'), 1); await done;
  await new Promise((r) => setTimeout(r, 2)).then(() => mark('then after timer'));
  await (async function* () { yield 1; await sleep(1); yield 2; })().next(); mark('async gen');
  try { await Promise.reject(new Error('x')); } catch { mark('catch'); }
  await new Promise((r) => { const t = setTimeout(() => {}, 1000); clearTimeout(t); setTimeout(r, 1); }); mark('after clear');
  return seen;
}
const [a, b, c] = await Promise.all([als.run('req-1', request, 'req-1', 3), als.run('req-2', request, 'req-2', 1), als.run('req-3', () => request('req-3', 2))]);
const ok = (list, id) => list.every((e) => e.endsWith('=' + id));
p('interleaved', ok(a, 'req-1'), ok(b, 'req-2'), ok(c, 'req-3'), a.length, a.filter((e) => !e.endsWith('=req-1')));
p('after run', als.getStore());
// run returns, nested, exit, sync throw restores.
p('run return', als.run(1, (x, y) => [als.getStore(), x, y], 'x', 'y'));
p('nested', als.run('outer', () => [als.getStore(), als.run('inner', () => als.getStore()), als.getStore()]));
p('exit', als.run('s', () => [als.exit(() => als.getStore()), als.getStore(), als.exit((v) => v, 'arg')]));
try { als.run('throwing', () => { throw new Error('t'); }); } catch (e) { p('throw restores', e.message, als.getStore()); }
// enterWith.
await new Promise((r) => setTimeout(() => { als.enterWith('entered'); p('enterWith', als.getStore()); setTimeout(() => { p('enterWith timer', als.getStore()); r(); }, 1); }, 1));
p('enterWith scoped', als.getStore());
// Multiple instances.
const als2 = new AsyncLocalStorage();
const multi = await als.run('A', () => als2.run('B', async () => { await sleep(1); const r = [als.getStore(), als2.getStore()]; als.exit(() => r.push(als.getStore(), als2.getStore())); return r; }));
p('multiple', multi, als.getStore(), als2.getStore());
p('cross', await als2.run('only2', async () => { await null; return [als.getStore(), als2.getStore()]; }));
// snapshot and bind.
const snap = als.run('snap', () => AsyncLocalStorage.snapshot());
p('snapshot', snap(() => als.getStore()), snap((x) => x + als.getStore(), '>'), als.getStore());
const bound = als.run('bound', () => AsyncLocalStorage.bind(() => als.getStore()));
p('bind', bound(), als.run('other', bound));
const multiSnap = als.run('m1', () => als2.run('m2', () => AsyncLocalStorage.snapshot()));
p('snapshot multi', multiSnap(() => [als.getStore(), als2.getStore()]));
// disable.
const als3 = new AsyncLocalStorage();
await als3.run('x', async () => { als3.disable(); p('disable', als3.getStore()); await null; p('disable after await', als3.getStore()); });
p('reenable', als3.run('y', () => als3.getStore()));
// AsyncResource.
const res = als.run('resource', () => new AsyncResource('MyResource'));
p('resource', res.runInAsyncScope(function (x) { return [als.getStore(), this, x]; }, 'thisArg', 'arg'), typeof res.asyncId(), typeof res.triggerAsyncId(), als.getStore());
const rbound = als.run('rb', () => { const r = new AsyncResource('B'); return r.bind(function () { return [als.getStore(), this === undefined]; }); });
p('resource.bind', rbound(), typeof rbound.asyncResource);
const sbound = als.run('static', () => AsyncResource.bind((a) => als.getStore() + a));
p('AsyncResource.bind', sbound('!'));
const thisBound = als.run('t', () => AsyncResource.bind(function () { return this.v; }, 'X', { v: 'thisArg' }));
p('bind thisArg', thisBound());
p('emitDestroy', res.emitDestroy() === res);
p('resource errors', (() => { try { new AsyncResource(); } catch (e) { return [e.name, e.code]; } })());
// Promise chains created inside run keep the store when resolved outside.
let resolveLater; const later = als.run('later', () => new Promise((r) => { resolveLater = r; }).then(() => als.getStore()));
resolveLater(); p('resolved outside', await later);
const thenable = als.run('thenable', () => ({ then(r) { r(als.getStore()); } }));
p('thenable outside', await thenable);
p('instances', typeof als.name, new AsyncLocalStorage({ name: 'n' }).name, new AsyncLocalStorage({ defaultValue: 'dv' }).getStore());
