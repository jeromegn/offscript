function eq(a, b) { if (a !== b) throw new Error(a + ' !== ' + b); }
function heritage(n) {
  var events = '';
  class Base { constructor(v) { this.value = v; } method() { return this.value; } }
  var holder = { get parent() { events += 'get;'; return Base; } };
  function choose(v) { events += 'call;'; return v; }
  class Derived extends (choose(holder.parent)) {
    field = n + 1;
    method() { return super.method() + this.field; }
  }
  eq(events, 'get;call;');
  eq(new Derived(n).method(), 2 * n + 1);
  eq(Object.getPrototypeOf(Derived), Base);
  eq(Object.getPrototypeOf(Derived.prototype), Base.prototype);
  var C = class extends (n ? Base : null) {};
  eq(Object.getPrototypeOf(C.prototype), n ? Base.prototype : null);
  try { class Bad extends (() => Bad)() {} throw 'missing TDZ'; }
  catch (e) { eq(e instanceof ReferenceError, true); }
  try { class Bad extends (choose(1)) {} throw 'missing check'; }
  catch (e) { eq(e instanceof TypeError, true); }
  return Derived;
}
for (var i = 0; i < 5; i++) heritage(i);
print('oxc class heritage ok');
