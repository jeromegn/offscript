function assert(value) { if (!value) throw Error('setup sites'); }
var saved;
function make(seed, Parent) {
  var A = class extends Parent { read() { return this.seed + seed; } },
      value = new A(seed),
      expressions = [/a+/g, /b+/iy],
      numbers = [1, -0, 0.3, 99],
      object = { method() { return seed; }, get value() { return seed + 1; } };
  return { A: A, value: value, expressions: expressions, numbers: numbers, object: object };
}
class Parent { constructor(seed) { this.seed = seed; } }
var first = make(4, Parent), second = make(7, Parent);
assert(first.A !== second.A && first.value.read() === 8 && second.value.read() === 14);
assert(first.object.method !== second.object.method && first.object.method() === 4);
assert(second.object.value === 8 && Object.getOwnPropertyDescriptor(second.object, 'value').enumerable);
first.expressions[0].lastIndex = 2;
assert(first.expressions[0] !== second.expressions[0] && second.expressions[0].lastIndex === 0);
assert(first.expressions[1].sticky && first.expressions[1].ignoreCase);
assert(Object.is(first.numbers[1], -0) && first.numbers[2] === 0.3);
first.numbers[0] = 42;
assert(second.numbers[0] === 1);
for (var i = 0; i < 5; i++) assert(make(i, Parent).value.read() === i * 2);
assert(first.value.read() === 8 && first.object.method() === 4);
print('mixed setup, fresh literals, promotion');
var calls = [];
function Returning(seed) { calls.push(seed); return { seed: seed + 2 }; }
function construct(C, seed) {
  var Local = class { read() { return seed; } }, value = new C(seed);
  return [Local, value];
}
var returned = construct(Returning, 3);
assert(returned[1].seed === 5 && calls.join(',') === '3');
var proxy = new Proxy(Parent, { construct(target, args, receiver) { return Reflect.construct(target, args, receiver); } });
assert(construct(proxy, 8)[1].seed === 8);
try { construct({}, 1); assert(false); } catch (error) { assert(error instanceof TypeError); }
function Reenter(seed) { saved = make(20, Parent); this.seed = seed; }
assert(construct(Reenter, 11)[1].seed === 11 && saved.value.read() === 40);
assert(construct(Parent, 6)[1].seed === 6);
print('constructor result, proxy, throw, reentry');
