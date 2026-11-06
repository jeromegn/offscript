function eq(a, b) { if (a !== b) throw new Error(a + ' !== ' + b); }
function throws(f, type) { try { f(); } catch (e) { eq(e instanceof type, true); return; } throw new Error('expected throw'); }
function object(n, key, source, prototype) {
  let x = n;
  return {__proto__: prototype, x, [key]: function () { return x; },
    get value() { return this.x; }, set value(n) { this.x = n; },
    m(n) { return super.base + this.x + n; }, *g() { yield this.x; },
    async a(n) { return this.x + await n; }, ...source};
}
function arrays(a) { return [1, , ...a, 4]; }
function template(a, b) { return `a${a}b${b}c`; }
function symbols(key) { return {[key]: () => 1, '\ud800': 2, '\\ud800': 3, 1e21: 4}; }
function eight(f) { return f(1, 2, 3, 4, 5, 6, 7, 8); }
function sum(a,b,c,d,e,f,g,h) { return a+b+c+d+e+f+g+h; }
function make(C, value) { return new C(value); }
function Constructor(value) { this.value = value; this.target = new.target; }
function* generator(a) { return {a: yield a, [yield 'key']: yield 'value', values: [1, yield 2], text: `t${yield 3}`}; }
async function asyncLiteral(a) { return {values: [1, await a], text: `t${await 3}`}; }
for (var i = 0; i < 4; i++) {
  var proto = {base: 10}; var obj = object(2, 'fn', {extra: 9}, proto);
  eq(Object.getPrototypeOf(obj), proto); eq(obj.fn(), 2); eq(obj.fn.name, 'fn'); eq(obj.value, 2);
  eq(obj.m(3), 15); obj.value = 4; eq(obj.m(3), 17); eq(obj.g().next().value, 4);
  eq(obj.m.name, 'm'); eq(Object.hasOwn(obj.m, 'prototype'), false); throws(() => new obj.m(), TypeError);
  var get = Object.getOwnPropertyDescriptor(obj, 'value').get; eq(get.name, 'get value'); eq(Object.hasOwn(get, 'prototype'), false);
  var arr = arrays([2,3]); eq(arr.length, 5); eq(1 in arr, false); eq(arr.join(','), '1,,2,3,4');
  var key = Symbol('key'); var sym = symbols(key); eq(sym[key].name, '[key]'); eq(sym['\ud800'], 2); eq(sym['\\ud800'], 3); eq(sym['1e+21'], 4);
  var order = ''; var a = {toString() { order += 'a'; return 'A'; }}, b = {toString() { order += 'b'; return 'B'; }};
  eq(template(a,b), 'aAbBc'); eq(order, 'ab'); throws(() => template(Symbol(), 2), TypeError);
  eq(eight(sum), 36); var made = make(Constructor, 5); eq(made.value, 5); eq(made.target, Constructor);
  var iter = generator(1); eq(iter.next().value, 1); eq(iter.next(4).value, 'key');
  eq(iter.next('k').value, 'value'); eq(iter.next(5).value, 2); eq(iter.next(6).value, 3);
  var r = iter.next(7); eq(r.done, true); eq(r.value.a, 4); eq(r.value.k, 5); eq(r.value.values.join(','), '1,6'); eq(r.value.text, 't7');
}
async function main() {
  for (var i = 0; i < 4; i++) {
    var o = await asyncLiteral(Promise.resolve(4)); eq(o.values.join(','), '1,4'); eq(o.text, 't3');
    eq(await object(2, 'f', {}, {}).a(Promise.resolve(3)), 5);
  }
  print('oxc native literals ok');
}
main();
