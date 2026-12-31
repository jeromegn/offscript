// The interpreter keeps an activation's scope, `this`, handler and register
// window outside its instruction loop. Each function here changes some of them
// and then keeps executing instructions that depend on the new values.
function check(name, actual, expected) {
  if (actual !== expected) throw new Error(name + ': ' + actual + ' instead of ' + expected);
}
function thrown(f) { try { return 'returned ' + f(); } catch (e) { return e instanceof Error ? e.name : String(e); } }

// Handlers: replaced, nested, left by every completion, and re-entered.
function handlers(n) {
  let log = '';
  for (let i = 0; i < n; i++) {
    const keep = () => i;
    try {
      try {
        if (i % 4 == 1) throw 'a' + i;
        if (i % 4 == 2) continue;
        log += 'n' + keep();
      } catch (e) {
        let i = e + '!';
        log += i;
        if (e == 'a5') throw 'outer' + keep();
      } finally {
        log += 'f' + keep();
        if (i == 7) break;
      }
    } catch (e) {
      log += '<' + e + keep() + '>';
    } finally {
      log += ';';
    }
  }
  return log;
}
check('handlers', handlers(9),
  'n0f0;a1!f1;f2;n3f3;n4f4;a5!f5<outer55>;f6;n7f7;');
function overridden(x) {
  try { if (x) throw 1; return 'try'; } catch { return 'catch'; } finally { if (x == 2) return 'finally'; }
}
check('finally overrides', [overridden(0), overridden(1), overridden(2)].join(), 'try,catch,finally');
function rethrown() {
  var steps = 0;
  try {
    try { null.x; } finally { steps++; }
  } catch (e) {
    try { throw e; } catch (again) { steps += again === e ? 10 : 100; }
  }
  return steps;
}
check('rethrow', rethrown(), 11);

// A callee's handler, scope and `this` must not leak into its caller, whether
// the callee returns, throws through several frames or is a tail call.
function deep(n, f) { let local = n; if (n == 0) return f(); const r = deep(n - 1, f); return r + local; }
function caller(f) {
  let mine = 'kept';
  const read = () => mine;
  let caught = '';
  for (let i = 0; i < 3; i++) {
    try { caught += deep(i, f) + ','; } catch (e) { caught += e + i + read() + this.tag + ','; }
  }
  return caught + read() + this.tag;
}
check('returning callee', caller.call({ tag: 't' }, () => 1), '1,2,4,keptt');
check('throwing callee', caller.call({ tag: 't' }, () => { throw 'x'; }), 'x0keptt,x1keptt,x2keptt,keptt');
function tail(n, acc) { 'use strict'; return n == 0 ? acc : tail(n - 1, acc + n); }
check('tail calls', tail(200, 0), 20100);
function tailFromTry(n) { try { return n == 0 ? thrown(() => null.x) : tailFromTry(n - 1); } finally { n = -1; } }
check('calls inside try', tailFromTry(20), 'TypeError');

// Derived constructors: `this` appears during the activation.
class Base {
  static made = 0;
  constructor(x) { this.x = x; Base.made++; if (x === 'object') return { x: 'replaced' }; }
  who() { return 'base' + this.x; }
}
class Derived extends Base {
  #secret = this.x + 1;
  field = () => this.x;
  constructor(x, how) {
    const early = () => this;
    let before = thrown(early);
    if (how == 'none') return;
    if (how == 'try') { try { super(x); } finally { before += '|f'; } }
    else super(x);
    this.before = before;
    this.same = early() === this;
    if (how == 'twice') super(x);
  }
  who() { return super.who() + this.#secret + this.field(); }
}
class ArrowSuper extends Base {
  constructor(x) { const early = () => this; const before = thrown(early); (() => super(x))(); this.log = before + this.x + (early() === this); }
}
check('derived', new Derived(1).who(), 'base121');
check('derived early this', new Derived(1).before + new Derived(1).same, 'ReferenceErrortrue');
check('super in an arrow', new ArrowSuper(2).log, 'ReferenceError2true');
check('super in try', new Derived(3, 'try').before + new Derived(3, 'try').who(), 'ReferenceError|fbase343');
check('no super', thrown(() => new Derived(4, 'none')), 'ReferenceError');
check('super twice', thrown(() => new Derived(5, 'twice')), 'ReferenceError');
check('replaced this', new Derived('object').x, 'replaced');
check('made', Base.made, 9);

// Parameter scopes, sloppy `arguments`, block scopes and closures per iteration.
function parameters(a, b = () => a, c = (a = a + 1, b())) { var a; const seen = a; a = 'body'; return [seen, b(), c].join(); }
check('parameter scope', parameters(1), '2,2,2');
function sloppy(a) { arguments[0] = 'changed'; { let a = 'block'; var inner = a; } return a + inner + arguments.length; }
check('arguments', sloppy(1, 2), 'changedblock2');
function perIteration() {
  const made = [];
  for (let i = 0, j = 10; i < 4; i++, j--) { let k = i * j; made.push(() => i + ':' + j + ':' + k); if (i == 1) i++; }
  return made.map(f => f()).join();
}
check('iteration scopes', perIteration(), '0:10:0,2:9:9,3:8:24');
function eager(o) { switch (o.kind) { case 0: let z = 'zero'; return () => z; case 1: z = 'one'; return () => z; default: return () => o.kind; } }
check('switch scopes', [eager({ kind: 0 })(), thrown(() => eager({ kind: 1 })), eager({ kind: 2 })()].join(), 'zero,ReferenceError,2');

// Suspension saves and restores all of it.
function* generator(tag) {
  let total = 0;
  for (const step of [1, 2, 3]) {
    try { total += yield () => step + tag + this.name; if (total > 100) throw total; }
    catch (e) { total = -e; yield 'caught' + step; }
    finally { tag += step; }
  }
  return total + tag;
}
{
  const it = generator.call({ name: 'n' }, 't');
  const out = [it.next().value(), it.next(5).value(), it.next(200).value, it.next().value(), it.next(1).value];
  check('generator', out.join(), '1tn,2t1n,caught2,3t12n,-204t123');
  const closed = generator.call({ name: 'n' }, 't');
  closed.next();
  check('generator return', closed.return(7).value + '/' + closed.next().done, '7/true');
}

// Many calls in one loop: the frame's register window moves with the depth.
function depth(n) { if (n == 0) return 0; const a = n, b = depth(n - 1), c = a - b; return b + 1 + (c === a - b ? 0 : 1); }
let sum = 0;
for (let i = 0; i < 60; i++) sum += depth(i);
check('register windows', sum, 1770);
function overflow() { let here = 1; try { return overflow() + here; } catch (e) { return e instanceof RangeError ? here : -1; } }
check('after a stack overflow', overflow() >= 1, true);
check('handlers again', handlers(9), 'n0f0;a1!f1;f2;n3f3;n4f4;a5!f5<outer55>;f6;n7f7;');

async function suspended(x) {
  let log = '';
  for (let i = 0; i < 3; i++) {
    try { log += await (i == 1 ? Promise.reject('r' + i) : x + i); } catch (e) { log += e + this.tag; } finally { log += await ';'; }
  }
  return log;
}
suspended.call({ tag: '!' }, 'v').then(log => {
  check('async', log, 'v0;r1!;v2;');
  print('ok');
});
