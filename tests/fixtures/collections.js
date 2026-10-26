function exerciseCollections() {
  var a={},b={},s1=Symbol('same'),s2=Symbol('same'),fn=function(){}, keys=[a,b,s1,s2,fn,NaN,0,-0,undefined,null,true,false,'1',1,Infinity,-Infinity,1n,2n];
  var map=new Map();for(var i=0;i<keys.length;i++)map.set(keys[i],i);
  var values=[];for(var j=0;j<keys.length;j++)values.push(map.get(keys[j]));
  var out=[map.size,values,map.has({}),map.has(Symbol('same')),map.get(0/0),map.get(BigInt('1'))];
  out.push([map.set('chain',1)===map,map.delete('chain'),map.delete('chain')]);
  var order=[],iter;
  map=new Map([['a',1],['b',2],['c',3]]);iter=map.entries();order.push(iter.next().value);map.delete('b');map.delete('a');map.set('a',4);order.push(iter.next().value);order.push(iter.next().value);order.push(iter.next().done);map.set('d',5);order.push(iter.next().done);out.push(order);
  map=new Map([['a',1],['b',2]]);iter=map.keys();out.push(iter.next().value);map.clear();map.set('c',3);out.push(iter.next().value);out.push(iter.next().done);
  map=new Map([['a',1],['b',2]]);order=[];map.forEach(function(v,k,m){order.push([k,v,m===map,this.marker]);if(k==='a'){m.delete('b');m.set('c',3);}}, {marker:7});out.push(order);
  map=new Map();for(var n=0;n<1024;n++)map.set('k'+n,n);var sum=0;for(var p=0;p<1024;p++){sum+=map.get('k'+p);if(p%2===0)map.delete('k'+p);}out.push([map.size,sum]);
  iter=map.keys();out.push(iter.next().value);for(var d=1;d<1000;d+=2)map.delete('k'+d);map.set('last',42);order=[];var step;while(!(step=iter.next()).done)order.push(step.value);out.push(order);
  var set=new Set([a,a,b,NaN,NaN,0,-0,'1',1]);out.push([set.size,set.has(a),set.has({}),set.has(0/0),set.add(a)===set]);
  var zs=new Set([-0]);out.push(1/zs.values().next().value===Infinity);
  var visited=[];set=new Set([1,2]);set.forEach(function(v,k,s){visited.push([v,k,s===set]);if(v===1){s.delete(2);s.add(3);}});out.push(visited);
  out.push([Set.prototype.keys===Set.prototype.values,Map.prototype[Symbol.iterator]===Map.prototype.entries]);
  var closed=0,custom={};custom[Symbol.iterator]=function(){return {next:function(){return {value:1,done:false};},return:function(){closed++;return {};}};};
  try{new Map(custom);}catch(e){}out.push(closed);
  var failures=0;try{Map();}catch(e){failures++;}try{Set();}catch(e){failures++;}try{Map.prototype.get.call({});}catch(e){failures++;}try{Set.prototype.add.call(new Map(),1);}catch(e){failures++;}out.push(failures);
  // Hashing must not call user coercion or expose identity as an own property.
  var hostile={toString:function(){throw new Error('coercion');},valueOf:function(){throw new Error('coercion');}};
  var before=Object.getOwnPropertyNames(hostile).join(',');map=new Map();map.set(hostile,123);out.push([map.get(hostile),Object.getOwnPropertyNames(hostile).join(',')===before,Object.getOwnPropertyNames(map).length]);
  out.push([Object.prototype.toString.call(map),Object.prototype.toString.call(set),map.valueOf()===map,Map[Symbol.species]===Map,Object.getOwnPropertyDescriptor(Map.prototype,'set').enumerable]);
  map=new Map([[1n,'one'],[0n,'zero'],[255n,'hex'],[-10n,'negative']]);
  out.push([map.get(BigInt('001')),map.get(BigInt('-0')),map.get(BigInt('0xff')),map.get(BigInt('-10'))]);
  var receiver={},prototype={};Object.defineProperty(prototype,'value',{set:function(v){this.saved=v;},get:function(){return this.saved;}});receiver=Object.create(prototype);receiver.value=42;
  out.push([receiver.value,Object.getOwnPropertyDescriptor(receiver,'value')!==undefined,Object.getOwnPropertyDescriptor(receiver,'saved')!==undefined]);
  var invalidBigInts=0,invalid=['+','-','0xffz'];
  for(var t=0;t<invalid.length;t++){try{BigInt(invalid[t]);}catch(e){if(e.name==='SyntaxError')invalidBigInts++;}}
  out.push(invalidBigInts);
  return out;
}
