var trace = '';
function C(a, b, c, d, e) { this.sum = a + b + c + d + e; }
function run(Ctor) { return new Ctor(1, 2, 3, 4, 5); }
function target() { trace += 'C'; return C; }
function arg(n) { trace += n; return n; }
function ordered() { return new (target())(arg(1), arg(2), arg(3), arg(4), arg(5)); }
function failArgs() { return new (3)(arg(7)); }
function FromNative() { this.native = new.target === FromNative; }
function NativeThrows() { try { throw 19; } finally { trace += 'F'; } }
function ThrowCold() { throw 23; }
function ThrowHot() { return new ThrowCold(); }
function primitive() { return 4; }
function object() { return { answer: 9 }; }
class Parent { constructor(a) { this.parent = a; } }
class Derived extends Parent { constructor(a) { super(a); this.derived = true; } }
function derived() { return new Derived(8); }
function builtin() { return new Number(7).valueOf() + new Date(0).getTime(); }
var Bound = C.bind(null, 10, 20);
var P = new Proxy(C, { construct: function (target, args) { return { sum: args[2] }; } });
for (var i = 0; i < 4; ++i) {
  print(run(C).sum + ' ' + run(Bound).sum + ' ' + run(P).sum);
  trace = ''; print(ordered().sum + ' ' + trace);
  trace = ''; try { failArgs(); } catch (e) { print((e instanceof TypeError) + ' ' + trace); }
  print(run(FromNative).native + ' ' + (new primitive() instanceof primitive) + ' ' + new object().answer);
  print(derived().parent + ' ' + derived().derived + ' ' + builtin());
  trace = ''; try { run(NativeThrows); } catch (e) { print(e + ' ' + trace); }
  try { ThrowHot(); } catch (e) { print(e); }
}
