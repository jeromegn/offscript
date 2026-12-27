// Promise jobs, microtasks and await continuations are entered without the
// execution-context protocol when their code cannot observe it, and at their
// own strictness (fs_job_call0, fs_job_call1, fs_async_resume). What they can
// observe stays the same: receivers, strictness, `super`, errors and depth.
var global = globalThis;
var log = [];
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}

// Handlers of both kinds in one queue. A sloppy one creates a global, a
// strict one throws, whichever ran before it.
function sloppyHandler(value) {
  check(this, global, 'sloppy handler receiver');
  implicitFromJob = value;
  return typeof implicitFromJob;
}
function strictHandler(value) {
  'use strict';
  check(this, undefined, 'strict handler receiver');
  try { undeclaredInStrictJob = value; } catch (error) { return error.name; }
  return 'no error';
}
function throwing(strict) {
  return strict
    ? function () { 'use strict'; throw new TypeError('strict'); }
    : function () { throw new RangeError('sloppy'); };
}

class Base { name() { return 'base'; } static kind() { return 'Base'; } }
class Derived extends Base {
  name() { return 'derived'; }
  // The body after the await reads its [[HomeObject]].
  async direct(value) { await value; return super.name() + this.name(); }
  async arrow(value) { await value; const inner = () => super.name(); await 0; return inner(); }
  async nested(value) { await value; const inner = async () => { await 0; return super.name(); }; return inner(); }
  static async kinds() { await 0; return super.kind(); }
}

async function sloppyAwait(value) {
  const first = await value;
  implicitFromAwait = first;
  const receiver = (function () { return this === global; })();
  try { await Promise.reject(new Error('x' + first)); } catch (error) { return error.message + receiver + (this === global); }
}
async function strictAwait(value) {
  'use strict';
  const first = await value;
  let name = 'none';
  try { undeclaredAfterAwait = first; } catch (error) { name = error.name; }
  await null;
  try { Object.freeze([1]).push(2); } catch (error) { name += error.name; }
  return name + (this === undefined);
}
// Accessors of the other strictness, called by the runtime from both.
const mixed = {
  get sloppy() { implicitFromGetter = 1; return isSloppyReceiver.call(1); },
  get strict() { 'use strict'; try { undeclaredInGetter = 1; } catch (error) { return error.name; } },
};
function isSloppyReceiver() { return typeof this; }
async function accessors() { 'use strict'; await 0; return mixed.sloppy + mixed.strict + mixed.sloppy; }
async function sloppyAccessors() { await 0; return mixed.strict + mixed.sloppy; }
const throwingAccessor = { get strict() { 'use strict'; throw new Error('strict getter'); } };
async function afterThrowingAccessor() {
  await 0;
  try { throwingAccessor.strict; } catch { afterThrow = 1; }
  return afterThrow;
}

// The same depth is available to a continuation however often one threw.
function depth() { let n = 0; try { (function r() { n++; r(); })(); } catch {} return n; }
async function overflowing() { await 0; (function r() { r(); })(); }
async function resumedDepth() { await 0; return depth(); }

async function* items() { try { yield await 1; yield 2; } finally { await 0; log.push('closed'); } }

async function main() {
  const derived = new Derived();
  for (let i = 0; i < 40; i++) {
    const ready = Promise.resolve(i);
    const results = await Promise.all([
      ready.then(sloppyHandler), ready.then(strictHandler), ready.then(sloppyHandler),
      ready.then(throwing(true)).catch((error) => error.message),
      ready.then(throwing(false)).then(null, (error) => error.message),
      ready.then(sloppyHandler.bind(global)),
      new Proxy(ready.then.bind(ready), {})(new Proxy(strictHandler, {})),
      sloppyAwait(i), strictAwait(i), accessors(), sloppyAccessors(), afterThrowingAccessor(),
      derived.direct(i), derived.arrow(i), derived.nested(i), Derived.kinds(),
    ]);
    check(results.join(), 'number,ReferenceError,number,strict,sloppy,number,ReferenceError,x' + i
      + 'truetrue,ReferenceErrorTypeErrortrue,objectReferenceErrorobject,ReferenceErrorobject,1,'
      + 'basederived,base,base,Base', 'results');
    check(implicitFromAwait, i, 'sloppy continuation');
  }

  // finally: its result is awaited, its exception replaces the outcome.
  const order = [];
  await Promise.resolve(1).finally(function () { order.push(this === global); return Promise.resolve(9); })
    .then((value) => order.push(value));
  await Promise.reject(2).finally(function () { 'use strict'; order.push(this === undefined); })
    .catch((value) => order.push(value));
  await Promise.resolve(3).finally(function () { 'use strict'; throw new Error('final'); })
    .catch((error) => order.push(error.message));
  await Promise.reject(4).finally(() => Promise.reject(5)).catch((value) => order.push(value));
  check(order.join(), 'true,1,true,2,final,5', 'finally');

  // A custom capability, a thenable, microtasks and a closed generator.
  class Capability extends Promise {}
  check(await Capability.resolve(1).then((value) => value + 1), 2, 'custom capability');
  check(await { then(resolve) { 'use strict'; resolve(this === undefined ? 0 : 7); } }, 7, 'thenable');
  await new Promise((resolve) => {
    queueMicrotask(function () { log.push(this === global || this === undefined); });
    queueMicrotask(function () { 'use strict'; log.push(this === undefined); });
    queueMicrotask(resolve);
  });
  for await (const item of items()) { if (item === 1) break; }
  check(log.join(), 'true,true,closed', 'microtasks');

  const before = await resumedDepth();
  for (let i = 0; i < 5; i++) {
    check(await overflowing().catch((error) => error instanceof RangeError), true, 'overflow in a continuation');
  }
  check(await resumedDepth(), before, 'depth after overflows');
}
main().then(() => console.log('ok'), (error) => console.log('failed', error && error.stack));
// The code after the first jobs were queued still runs sloppy.
afterQueueing = 1;
check(afterQueueing, 1, 'script strictness');
