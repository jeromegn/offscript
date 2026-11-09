function assert(ok, message) { if (!ok) throw new Error(message); }
function* counter(start, end) {
  var total = start;
  for (let i = start; i < end; i++) { total += yield i; }
  return total;
}
const c = counter(2, 5);
assert(c.next(100).value === 2, 'first next argument ignored');
assert(c.next(10).value === 3, 'second yield');
assert(c.next(20).value === 4, 'third yield');
let done = c.next(30); assert(done.done && done.value === 62, 'promoted parameters and vars');
function* defaults(a = 7, b = () => a) { yield b(); a = 9; yield b(); return arguments.length; }
const d = defaults(); assert(d.next().value === 7 && d.next().value === 9 && d.next().value === 0, 'default capture');
function* mapped(a) { yield arguments[0]; a = 3; yield arguments[0]; arguments[0] = 4; return a; }
const m = mapped(2); assert(m.next().value === 2 && m.next().value === 3 && m.next().value === 4, 'mapped arguments');
let entered = 0;
function* lazy(a) { entered++; yield a; }
const l = lazy(8); assert(entered === 0, 'delayed body'); assert(l.next().value === 8 && entered === 1, 'initial frame');
const obj = { n: 11, *go(x) { yield this.n + x; this.n++; yield this.n; } };
const g = obj.go(5); assert(g.next().value === 16 && g.next().value === 12, 'receiver');
const closures = [];
function* captured() { let x = 1; const get = () => x; yield get; x = 8; yield get; for (let i = 0; i < 3; i++) { closures.push(() => i); yield i; } }
const p = captured(), get = p.next().value;
assert(get() === 1 && p.next().value === get && get() === 8, 'mutable captured cell');
while (!p.next().done) {}
assert(closures.map(f => f()).join(',') === '0,1,2', 'iteration captures');
function* cleanup() { let n = 3; try { yield n; } finally { n++; yield n; } return n + 1; }
const f = cleanup(); assert(f.next().value === 3 && f.return(99).value === 4, 'return finally');
done = f.next(); assert(done.done && done.value === 99, 'pending return');
function* thrown() { let x = 5; try { yield 1; } catch (e) { x += e; yield x; } return x; }
const t = thrown(); t.next(); assert(t.throw(2).value === 7 && t.next().value === 7, 'throw locals');
function* tdz() { yield 1; yield x; let x = 4; }
const z = tdz(); z.next(); let failed = false; try { z.next(); } catch (e) { failed = e instanceof ReferenceError; } assert(failed && z.next().done, 'tdz');
if (typeof globalThis.eval === 'function') {
  const dynamic = globalThis.eval('(function* (x) { yield x; eval("x = 9"); return x; })')(3);
  assert(dynamic.next().value === 3 && dynamic.next().value === 9, 'eval fallback');
}
(async function () {
  async function* ag(x) { let n = x; yield n; n += await Promise.resolve(2); yield n; return n + 1; }
  const a = ag(5); assert((await a.next()).value === 5 && (await a.next()).value === 7 && (await a.next()).value === 8, 'async generator');
  print('ok');
})();
