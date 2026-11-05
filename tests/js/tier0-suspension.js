function check(value, expected) {
  var actual = JSON.stringify(value);
  if (actual !== expected) throw new Error(actual + ' != ' + expected);
}
function* sequence(seed) {
  var x = seed + (yield seed);
  yield x;
  return x + 1;
}
var old = sequence(10);
check(old.next(), '{"value":10,"done":false}');
var newer = sequence(20);
check(newer.next(), '{"value":20,"done":false}');
check(old.next(2), '{"value":12,"done":false}');
check(newer.next(3), '{"value":23,"done":false}');
check(old.next(), '{"value":13,"done":true}');
check(old.next(), '{"done":true}');
function* cleanup(log) {
  try {
    try { yield 1; } catch (e) { log.push('caught:' + e); yield 2; }
  } finally { log.push('finally'); yield 3; }
  return 4;
}
var log = [], g = cleanup(log);
check(g.next(), '{"value":1,"done":false}');
check(g.throw('x'), '{"value":2,"done":false}');
check(g.return(9), '{"value":3,"done":false}');
check(g.next(), '{"value":9,"done":true}');
check(log, '["caught:x","finally"]');
function* lexical() {
  for (let i = 0; i < 3; i++) { let n = i + 4; yield function () { return n; }; }
}
var l = lexical(), f = l.next().value, h = l.next().value;
check([f(), h()], '[4,5]');
var init = 0;
function* parameters(x = ++init) { yield x; }
var p = parameters();
check(init, '1');
check(p.next(), '{"value":1,"done":false}');
async function sum(x) { var y = await x; return y + (await 2); }
sum(3).then(function (x) { check(x, '5'); print('async'); });
sum(Promise.reject('bad')).catch(function (x) { check(x, '"bad"'); print('rejected'); });
async function* asyncSequence(x) { yield await x; return x + 1; }
var ag = asyncSequence(6);
ag.next().then(function (r) { check(r, '{"value":6,"done":false}'); return ag.next(); }).then(function (r) { check(r, '{"value":7,"done":true}'); print('async generator'); });
print('sync');
function* delegating(values) { try { return yield* values; } finally { log.push('delegate-finally'); } }
var delegated = delegating([1, 2]);
check(delegated.next(), '{"value":1,"done":false}');
check(delegated.return(7), '{"value":7,"done":true}');
var calls = [], exact = { done: false, get value() { throw new Error('value read'); } };
var custom = { [Symbol.iterator]: function () { return this; }, next: function (v) { calls.push(v); return exact; }, return: function (v) { return { value: v + 1, done: true }; } };
var delegate = delegating(custom);
if (delegate.next() !== exact) throw new Error('identity');
check(delegate.return(7), '{"value":8,"done":true}');
async function* asyncDelegating() { return yield* [8, 9]; }
var ad = asyncDelegating();
ad.next().then(function (r) { check(r, '{"value":8,"done":false}'); return ad.return(10); }).then(function (r) { check(r, '{"value":10,"done":true}'); print('async delegate'); });
// A suspended method keeps the original home object after its entry tiers up.
class SuspensionBase { value() { return this.seed + 1; } }
class SuspensionChild extends SuspensionBase {
  *values() { yield super.value(); yield super.value() + 1; }
}
var suspendedReceiver = new SuspensionChild(); suspendedReceiver.seed = 30;
var superOld = suspendedReceiver.values();
check(superOld.next(), '{"value":31,"done":false}');
for (var si = 0; si < 3; si++) {
  var superNew = suspendedReceiver.values();
  check(superNew.next(), '{"value":31,"done":false}');
  check(superNew.next(), '{"value":32,"done":false}');
}
check(superOld.next(), '{"value":32,"done":false}');
// Parameter-created closures and body vars use different environments.
function* suspendedParameterScope(read = () => 41) {
  var initial = 1;
  yield initial;
  var afterResume = 2;
  yield afterResume;
  return read();
}
var splitOld = suspendedParameterScope();
check(splitOld.next(), '{"value":1,"done":false}');
for (var pi = 0; pi < 3; pi++) {
  var splitNew = suspendedParameterScope();
  check(splitNew.next(), '{"value":1,"done":false}');
  check(splitNew.next(), '{"value":2,"done":false}');
  check(splitNew.next(), '{"value":41,"done":true}');
}
check(splitOld.next(), '{"value":2,"done":false}');
check(splitOld.next(), '{"value":41,"done":true}');
function suspensionTemplateSite(strings) { return strings; }
function* suspendedTemplateIdentity() {
  for (var ti = 0; ti < 2; ti++) yield suspensionTemplateSite`same site`;
}
var templateOld = suspendedTemplateIdentity();
var templateIdentity = templateOld.next().value;
for (var tci = 0; tci < 3; tci++) {
  var templateNew = suspendedTemplateIdentity();
  if (templateNew.next().value !== templateIdentity || templateNew.next().value !== templateIdentity)
    throw new Error('template identity after promotion');
}
if (templateOld.next().value !== templateIdentity) throw new Error('suspended template identity');
