function check(value, label) { if (!value) throw new Error(label); }
var order = '';
function argument() { order += 'a'; return 17; }
function construct(target) { return new target(argument()); }
var method = { m() {} }.m;
var invalid = [undefined, null, true, 1, 'text', {}, [], Symbol('x'), 1n,
  () => 1, method, function* () {}, async function () {}];
for (var i = 0; i < invalid.length; i++) {
  order = '';
  var failure;
  try { construct(invalid[i]); } catch (error) { failure = error; }
  check(failure instanceof TypeError, 'invalid constructor type');
  check(failure.message === 'Value is not a constructor', 'original constructor error');
  check(order === 'a', 'arguments before constructor validation');
}
var proxyArrow = new Proxy(() => 1, { construct() { throw new Error('unreachable trap'); } });
var failure;
try { construct(proxyArrow); } catch (error) { failure = error; }
check(failure instanceof TypeError, 'proxy cannot acquire constructibility');
function Good(value) { this.value = value; }
for (var i = 0; i < 32; i++) check(construct(Good).value === 17, 'valid constructor after failures');
var proxy = new Proxy(Good, {
  get(target, key, receiver) {
    if (key === 'prototype') order += 'p';
    return Reflect.get(target, key, receiver);
  }
});
order = '';
check(construct(proxy).value === 17 && order === 'ap', 'prototype lookup order');
var args = { get length() { throw new Error('unexpected argument lookup'); } };
var reflectFailure;
try { Reflect.construct(method, args); } catch (error) { reflectFailure = error; }
check(reflectFailure instanceof TypeError, 'Reflect validates before argument lookup');
print('constructor validation cold path ok');
