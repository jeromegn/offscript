import timers from 'node:timers'; import t2 from 'timers';
import tp, { setTimeout as sleep, setImmediate as immP, setInterval as every, scheduler } from 'node:timers/promises';
const out = []; const p = (...a) => out.push(a.map(x => JSON.stringify(x)).join(' '));
p(timers === t2, timers.setTimeout === setTimeout, timers.setImmediate === setImmediate, timers.clearImmediate === clearImmediate, typeof timers.promises, timers.promises === tp);
const t = setTimeout(() => p('never'), 5); p(typeof t, typeof t.ref, t.hasRef(), t.unref() === t, t.hasRef(), t.ref() === t, typeof +t, typeof t[Symbol.toPrimitive]);
clearTimeout(t);
const t3 = setTimeout(() => p('never2'), 5); clearTimeout(+t3);
const im = setImmediate(() => p('never3')); clearImmediate(im); p(typeof im, typeof im.hasRef);
const arg = await new Promise(r => setTimeout((a, b) => r([a, b]), 1, 'x', 'y')); p('args', arg);
const imArg = await new Promise(r => setImmediate((a) => r(a), 'im')); p('imm arg', imArg);
let n = 0; await new Promise(r => { const iv = setInterval(() => { n++; if (n === 3) { clearInterval(iv); r(); } }, 1); }); p('interval', n);
// Wide margins: the refreshed timer is due 300 ms after the refresh.
let fired = 0; const rt = setTimeout(() => fired++, 300);
await sleep(150); rt.refresh(); await sleep(200); p('refresh before', fired); await sleep(250); p('refresh after', fired);
p('sleep val', await sleep(1, 'v'), await immP('iv'));
const ac = new AbortController(); const pr = sleep(1000, 'x', { signal: ac.signal }); ac.abort();
try { await pr; } catch (e) { p('abort', e.name, e.code, e.message); }
try { await sleep(1, 'x', { signal: AbortSignal.abort('why') }); } catch (e) { p('pre-abort', e.name, e.cause); }
const ac2 = new AbortController(); try { const pi = immP('z', { signal: ac2.signal }); ac2.abort(); await pi; } catch (e) { p('imm abort', e.name); }
const vals = []; for await (const v of every(1, 'tick')) { vals.push(v); if (vals.length === 3) break; } p('every', vals);
const ac3 = new AbortController(); const vals2 = [];
try { for await (const v of every(1, 'k', { signal: ac3.signal })) { vals2.push(v); if (vals2.length === 2) ac3.abort(); } } catch (e) { p('every abort', e.name, vals2.length); }
p('scheduler', typeof scheduler.wait, await scheduler.wait(1) === undefined);
try { await sleep(1, 'x', { signal: 1 }); } catch (e) { p(e.name, e.code); }
console.log(out.join('\n'));
