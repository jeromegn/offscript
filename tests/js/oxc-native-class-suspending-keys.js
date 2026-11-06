function eq(a,b) { if(a!==b) throw Error(a+' !== '+b); }
class Parent { value() { return 7; } }
function* heritage() {
 class Child extends (yield Parent) { own=3; }
 return new Child().value()+new Child().own;
}
function* keys(n) {
 class C {
  [yield 'method']() { return n; }
  [yield 'field'] = n+1;
  static [yield 'static'] = n+2;
 }
 return C;
}
for(var pass=0;pass<4;pass++) {
 var it=heritage(); eq(it.next().value,Parent); eq(it.next(Parent).value,10);
 it=keys(pass);
 eq(it.next().value,'method'); eq(it.next('m').value,'field');
 eq(it.next('f').value,'static');
 var result=it.next('s'); eq(result.done,true);
 var C=result.value, object=new C();
 eq(object.m(),pass); eq(object.f,pass+1); eq(C.s,pass+2);
}
print('oxc suspending class keys ok');
