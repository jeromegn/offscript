var events = [];
function check(value, expected) {
  if (JSON.stringify(value) !== expected) throw new Error(JSON.stringify(value) + ' != ' + expected);
}
async function iterate(input, abrupt) {
  try {
    for await (const value of input) {
      events.push(value);
      if (abrupt) throw 42;
      break;
    }
  } catch (e) { events.push(e); }
}
function iterator() {
  return { [Symbol.asyncIterator]: function () { return this; },
    next: function () { check(arguments.length, '0'); return Promise.resolve({ value: 3, done: false }); },
    return: function () { events.push('close'); return Promise.reject('closing'); }
  };
}
iterate(iterator(), true).then(function () {
  check(events, '[3,"close",42]'); events.length = 0;
  return iterate(iterator(), false);
}).then(function () {
  check(events, '[3,"close","closing"]'); events.length = 0;
  return (async function () { for await (let n of [Promise.resolve(1), 2]) events.push(n); })();
}).then(function () { check(events, '[1,2]'); print('for await'); });
async function* producer() { try { yield 1; yield 2; } finally { await 0; yield 3; } }
var old = producer(), newer = producer();
old.next().then(function (r) {
  check(r, '{"value":1,"done":false}');
  return old.return(Promise.resolve(9));
}).then(function (r) {
  check(r, '{"value":3,"done":false}');
  return old.next();
}).then(function (r) { check(r, '{"value":9,"done":true}'); print('async return'); });
var lexical = { value: 7, method: function () { return async () => (await 0, this.value); } };
var arrow = lexical.method();
arrow().then(function (v) { check(v, '7'); return arrow(); }).then(function (v) { check(v, '7'); print('async arrow'); });
async function synchronousAwaitErrors() {
  var promise = Promise.resolve(1);
  Object.defineProperty(promise, 'constructor', { get: function () { throw 'constructor'; } });
  var count = 0;
  for (var i = 0; i < 1100; i++) {
    try { await promise; } catch (e) { check(e, '"constructor"'); count++; }
  }
  check(count, '1100');
}
synchronousAwaitErrors().then(function () { print('await constructor'); });
async function* neverStarted(bytes) { throw new Error('body ran'); yield bytes[0]; }
var notStartedReturn = neverStarted(new Uint8Array(65536));
notStartedReturn.return(13).then(function (r) { check(r, '{"value":13,"done":true}'); });
var notStartedThrow = neverStarted(new Uint8Array(65536));
notStartedThrow.throw(14).catch(function (e) { check(e, '14'); });
class AsyncSuspensionBase { value() { return this.seed + 1; } }
class AsyncSuspensionChild extends AsyncSuspensionBase {
  async valueLater() { await 0; return super.value(); }
  async *valuesLater() { yield super.value(); await 0; yield super.value() + 1; }
}
var asyncReceiver = new AsyncSuspensionChild(); asyncReceiver.seed = 40;
for (var ai = 0; ai < 4; ai++) {
  asyncReceiver.valueLater().then(function (v) { check(v, '41'); });
  var asyncSuperGenerator = asyncReceiver.valuesLater();
  asyncSuperGenerator.next().then(function (r) { check(r, '{"value":41,"done":false}'); });
  asyncSuperGenerator.next().then(function (r) { check(r, '{"value":42,"done":false}'); });
}
async function suspendedAsyncParameterScope(read = () => 41) {
  await 0;
  var afterResume = 2;
  return afterResume + read();
}
for (var api = 0; api < 4; api++) {
  suspendedAsyncParameterScope().then(function (v) { check(v, '43'); });
}
function asyncSuspensionTemplateSite(strings) { return strings; }
async function asyncSuspendedTemplateIdentity() {
  await 0;
  return asyncSuspensionTemplateSite`same async site`;
}
var asyncTemplateIdentity;
asyncSuspendedTemplateIdentity().then(function (site) {
  asyncTemplateIdentity = site;
  return asyncSuspendedTemplateIdentity();
}).then(function (site) {
  if (site !== asyncTemplateIdentity) throw new Error('async template identity after promotion');
  return asyncSuspendedTemplateIdentity();
}).then(function (site) {
  if (site !== asyncTemplateIdentity) throw new Error('async native template identity');
});
