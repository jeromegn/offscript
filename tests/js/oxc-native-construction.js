function eq(a, b) { if (a !== b) throw new Error(a + ' !== ' + b); }
function make(C, value) { return new C(value); }
function wide(C) { return new C(1, 2, 3, 4, 5, 6); }
function many(C) { return new C(1, 2, 3, 4, 5, 6, 7, 8); }
function nested(C) { return new C(new C(7)); }
function mutate(C, prototype) { return new C(C.prototype = prototype); }
function invalid(C, log) { return new C(log.push('argument')); }
function K(value) { this.value = value; this.target = new.target; }
function Sum(a,b,c,d,e,f,g,h) { this.value = a+b+c+d+e+f+(g || 0)+(h || 0); }
function Returns(value) { return {value: value}; }
class Base { constructor(value) { this.value = value; this.target = new.target; } }
class Derived extends Base { constructor(value) { super(value); } }
var Bound = K.bind(null, 19);
var ProxyK = new Proxy(K, {});
var trapCount = 0;
var Trapped = new Proxy(K, {construct(target, args, newTarget) { trapCount++; return {value: args[0], target: newTarget}; }});
function* suspended(C) { return new C(yield 'argument'); }
for (var i = 0; i < 5; i++) {
  var a = make(K, i); eq(a.value, i); eq(a.target, K); eq(Object.getPrototypeOf(a), K.prototype);
  var p = {tag: i}; var b = mutate(K, p); eq(Object.getPrototypeOf(b), p); eq(b.value, p);
  eq(Object.getPrototypeOf(a) === p, false);
  K.prototype = 1; eq(Object.getPrototypeOf(make(K, 1)), Object.prototype);
  Object.defineProperty(K, 'prototype', {value: {tag: i}}); eq(make(K, 2).tag, i);
  eq(make(Base, i).target, Base); eq(make(Derived, i).target, Derived);
  eq(make(Bound, 1).value, 19); eq(make(ProxyK, i).target, ProxyK);
  eq(make(Trapped, i).target, Trapped); eq(make(Returns, i).value, i);
  eq(wide(Sum).value, 21); eq(many(Sum).value, 36);
  eq(nested(K).value.value, 7); eq(make(Array, 3).length, 3);
  var log = []; var caught = false;
  try { invalid({}, log); } catch (e) { caught = e instanceof TypeError; }
  eq(caught, true); eq(log.join(), 'argument');
  var gen = suspended(K); eq(gen.next().value, 'argument');
  var result = gen.next(i); eq(result.done, true); eq(result.value.value, i);
}
eq(trapCount, 5);
print('oxc native construction ok');
