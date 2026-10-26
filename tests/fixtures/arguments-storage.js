function eq(actual, expected) {
  if (actual !== expected) throw new Error('arguments storage: '+actual+' != '+expected);
}
function keep() { 'use strict'; return arguments; }
function lengthAndIndex(a, b) {
  'use strict';
  eq(arguments.length,2); eq(arguments[0],a); eq(arguments[-0],a);
  eq(arguments[1],b); eq(typeof arguments,'object');
  return arguments;
}
var a=lengthAndIndex(7,undefined), b=keep(7,undefined), alias=a;
eq(a===alias,true); eq(a===b,false); eq(Array.isArray(a),false);
eq(Object.getPrototypeOf(a),Object.prototype);
eq(Object.keys(a).join(','),'0,1');
// The existing runtime does not provide the strict callee poison-pill property.
eq(Object.getOwnPropertyNames(a).slice(0,3).join(','),'0,1,length');
var d=Object.getOwnPropertyDescriptor(a,'length');
eq(d.value,2); eq(d.writable,true); eq(d.enumerable,false); eq(d.configurable,true);
a[0]=9; eq(alias[0],9); eq(b[0],7);
a.length=1; eq(a[1],undefined); eq(Object.keys(a).join(','),'0,1');
delete a[0]; eq(a[0],undefined); eq(b[0],7);
a[0]=12; eq(a[0],12);
var symbol=Symbol('extra'); a[symbol]=5; eq(a[symbol],5); eq(b[symbol],undefined);
delete a[symbol]; eq(a[symbol],undefined);

// An inherited getter can expose its receiver and mutate it. The first fallback
// must materialize once, and later indexed reads must see those mutations.
Object.defineProperty(Object.prototype,'77',{
  configurable:true,
  get:function(){ this[0]=31; return this; }
});
function inherited() {
  'use strict';
  eq(arguments[0],5);
  var first=arguments[77], second=arguments[77];
  eq(first,arguments); eq(second,first); eq(arguments[0],31);
  return arguments;
}
var inheritedArgs=inherited(5); eq(inheritedArgs[0],31);
delete Object.prototype['77'];

// Initial own indices never invoke inherited setters, including when the
// first operation reflects the object and materializes descriptors.
var setterCalls=0;
Object.defineProperty(Object.prototype,'0',{
  configurable:true,set:function(){setterCalls++;}
});
var fresh=keep(41,42); eq(fresh[0],41);
eq(Object.getOwnPropertyDescriptor(fresh,'0').value,41); eq(setterCalls,0);
delete Object.prototype['0'];

function unmapped(value) { 'use strict'; arguments[0]=90; return value; }
eq(unmapped(11),11);
var keyed=keep(1,2,3), name='unseen-'+'property';
eq(keyed[name],undefined); keyed[name]=8; eq(keyed[name],8);
Object.defineProperty(keyed,'1',{get:function(){return this[0]+10;},configurable:true});
eq(keyed[1],11); keyed[0]=4; eq(keyed[1],14);
var map=new Map(); map.set(keyed,'kept'); keyed[2]=6; eq(map.get(keyed),'kept');
function descriptor() { 'use strict'; arguments.value=17; arguments.enumerable=true; return arguments; }
var target={}; Object.defineProperty(target,'answer',descriptor()); eq(target.answer,17);

function C() {} C.prototype=keep(22); var instance=new C();
eq(instance instanceof C,true); eq(instance[0],22);

var source=keep(23,{value:24}); var {...copied}=source;
eq(copied[0],23);copied[0]=99;eq(source[0],23);
eq(copied[1],source[1]);copied[1].value=25;eq(source[1].value,25);
var lengths=keep(1,2), getterReceiver;
Object.defineProperty(lengths,'length',{configurable:true,get:function(){getterReceiver=this;return 9;}});
eq(lengths.length,9);eq(getterReceiver,lengths);eq(lengths[1],2);
delete lengths.length;eq(lengths.length,undefined);eq(lengths[1],2);

// More than the small static-index table, and references that outlive the call.
var input=[];for(var i=0;i<70;i++)input.push(i*3);
var many=keep.apply(null,input);eq(many[69],207);
eq(Object.keys(many).length,70);eq(many[69],207);
var retained=[];for(var i=0;i<200;i++)retained.push(keep(i, {value:i}));
for(var i=0;i<200;i++){eq(retained[i][0],i);eq(retained[i][1].value,i);}
console.log('arguments storage ok');
