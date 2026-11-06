function check(value, label) { if (!value) throw Error(label); }
var events = [];
var prototype = { method() { return this.value; }, get answer() { return this.value + 1; } };
var key = { toString() { events.push('key'); return 'computed'; } };
var object = {
  __proto__: prototype,
  value: 10,
  method() { return super.method() + 2; },
  get answer() { return super.answer + 3; },
  set answer(value) { this.value = value - 4; },
  [key]() { return this.value; },
  ['class']: class { static seen = this.name; },
  ...{ extra: 8 }
};
check(object.method() === 12 && object.answer === 14, 'home objects');
object.answer = 30;
check(object.computed() === 26 && events.join(',') === 'key', 'computed accessor');
check(object.class.seen === 'class', 'class named before static initialization');
check(Object.getOwnPropertyDescriptor(object, 'method').enumerable, 'method flags');
check(Object.getOwnPropertyDescriptor(object, 'answer').enumerable, 'accessor flags');
check(object.method.name === 'method', 'method name');
check(Object.getOwnPropertyDescriptor(object, 'answer').get.name === 'get answer', 'getter name');
var failed = false;
try { new object.method(); } catch (e) { failed = e instanceof TypeError; }
check(failed && object.extra === 8, 'method constructibility');
var symbol = Symbol('symbol');
var withSymbol = { [symbol]() { return new.target; } };
check(withSymbol[symbol].name === '[symbol]' && withSymbol[symbol]() === undefined, 'symbol method');
print('direct object methods passed');
