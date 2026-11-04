function equal(a,b) { if (!Object.is(a,b)) throw new Error(String(a) + ' != ' + String(b)); }
function read(s,k) { return s[k]; }
String.prototype[7] = 'inherited';
for (var i=0;i<4;i++) { equal(read('ab',7), 'inherited'); equal(read('ab','7'), 'inherited'); }
String.prototype[0] = 'shadowed'; equal(read('ab',-0), 'a'); equal(read('ab','0'), 'a');
var seen, calls=0;
Object.defineProperty(String.prototype,'7',{configurable:true,get:function(){'use strict';seen=this;calls++;return 'getter';}});
equal(read('ab',7),'getter'); equal(seen,'ab'); equal(calls,1);
var flat=['c','é'].join(''), rope=flat; for(var i=0;i<8;i++) rope+=rope;
equal(read(flat,7),'getter'); equal(seen,flat);
equal(read(rope,7),'é'); equal(calls,2);
var converted=0;
equal(read('ab',{[Symbol.toPrimitive]:function(hint){equal(hint,'string');converted++;return '7';}}),'getter');
equal(converted,1); equal(calls,3);
delete String.prototype[7];
var old=Object.getPrototypeOf(String.prototype), middle=Object.create(old);
Object.defineProperty(middle,'7',{configurable:true,get:function(){'use strict';seen=this;return 'parent';}});
Object.setPrototypeOf(String.prototype,middle);
equal(read('ab',7),'parent'); equal(seen,'ab');
var traps=0;
Object.setPrototypeOf(String.prototype,new Proxy(middle,{get:function(t,k,r){traps++;return Reflect.get(t,k,r);}}));
equal(read('ab',7),'parent'); equal(seen,'ab'); equal(traps,1);
Object.setPrototypeOf(String.prototype,old); delete String.prototype[0];
equal(read('ab',7),undefined);
String.prototype[2147483647]='large'; equal(read('ab',2147483647),'large'); delete String.prototype[2147483647];
print('ok');
