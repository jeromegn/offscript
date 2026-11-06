function eq(a, b) { if (a !== b) throw new Error(a + ' !== ' + b); }
function computed(n) {
  var events = '', key = { toString() { events += 'convert;'; return 'field'; } };
  function k(s) { events += s + ';'; return s; }
  var sym = Symbol('method');
  class C {
    [k('first')]() { return n; }
    [key] = (events += 'init;', n + 1);
    static [k('staticField')] = (events += 'staticInit;', n + 2);
    [k('last')]() { return this.field; }
    [sym]() { return n + 3; }
    static get [k('access')]() { return n + 4; }
    static { events += 'block;'; }
  }
  eq(events, 'first;convert;staticField;last;access;staticInit;block;');
  var a = new C(), b = new C();
  eq(a.field, n + 1); eq(a.first(), n); eq(a.last(), n + 1);
  eq(a[sym](), n + 3); eq(C.staticField, n + 2); eq(C.access, n + 4);
  eq(C.prototype[sym].name, '[method]');
  eq(Object.getOwnPropertyDescriptor(C, 'access').get.name, 'get access');
  eq(Object.keys(a).join(','), 'field');
  eq(events, 'first;convert;staticField;last;access;staticInit;block;init;init;');
  return C;
}
for (var i = 0; i < 5; i++) computed(i);
print('oxc computed class keys ok');
function keyed(key) { return class { [key] = key; }; }
var A = keyed('a'), B = keyed('b'), D = keyed('c');
eq(Object.keys(new A()).join(','), 'a');
eq(Object.keys(new B()).join(','), 'b');
eq(Object.keys(new D()).join(','), 'c');
function failure() {
  var init = 0;
  try {
    class C {
      static first = ++init;
      [(() => { throw 42; })()]() {}
    }
    throw 'missing key failure';
  } catch (e) { eq(e, 42); }
  eq(init, 0);
  try { var C = class Inner { [Inner]() {} }; throw 'missing TDZ'; }
  catch (e) { eq(e instanceof ReferenceError, true); }
  try { class C { static ['prototype']() {} } throw 'missing method check'; }
  catch (e) { eq(e instanceof TypeError, true); }
  try { class C { static ['prototype'] = 1; } throw 'missing field check'; }
  catch (e) { eq(e instanceof TypeError, true); }
  var good = class { ['ok']() { return 7; } };
  eq(new good().ok(), 7);
}
for (var i = 0; i < 4; i++) failure();
function keyClosures(n) {
 var saved;
 class Base {}
 class C extends (()=>Base)() {
   [(saved=()=>C, 'value')]() { return n; }
   static [(()=> 'staticKey')()]() { return n+1; }
   [(function key() { return 'field'; })()] = n+2;
 }
 eq(saved(),C); eq(new C().value(),n); eq(C.staticKey(),n+1);
 eq(new C().field,n+2);
 return C;
}
for(var i=0;i<4;i++) keyClosures(i);
