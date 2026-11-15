function check(v){if(!v)throw Error('Wasm error prototype')}
for(const name of ['CompileError','LinkError','RuntimeError']){
 const C=WebAssembly[name];
 const direct=new C('direct',{cause:71});check(direct instanceof C&&direct.message==='direct'&&direct.cause===71&&Error.isError(direct));
 for(const primitive of [undefined,null,false,0,'',Symbol('x')]){
  function Target(){};Target.prototype=primitive;
  const value=Reflect.construct(C,['message',{cause:42}],Target);
  check(Object.getPrototypeOf(value)===C.prototype&&value.message==='message'&&value.cause===42&&Error.isError(value));
  const bound=Target.bind(null),proxy=new Proxy(bound,{});
  check(Object.getPrototypeOf(Reflect.construct(C,[],proxy))===C.prototype);
 }
 const prototype={custom:true};function Target(){};Target.prototype=prototype;
 check(Object.getPrototypeOf(Reflect.construct(C,[],Target))===prototype);
 const instance=C('called');check(instance instanceof C&&instance.message==='called');
 const order=[];const custom=new Proxy(Target,{get(t,k,r){if(k==='prototype')order.push('prototype');return Reflect.get(t,k,r)}});
 const message={toString(){order.push('message');return 'converted'}};
 const options={get cause(){order.push('cause');return 7}};
 const ordered=Reflect.construct(C,[message,options],custom);
 check(order.join(',')==='prototype,message,cause'&&ordered.message==='converted'&&ordered.cause===7);
}
console.log('Wasm native error intrinsic prototypes true');
