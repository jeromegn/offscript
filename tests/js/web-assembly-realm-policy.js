// The realm-policy library fixture supplies two real Browser realms and a
// mutable host compilation policy. CLI/Node still exercise the allowed form.
(function(){
 function check(value,message){if(!value)throw Error(message)}
 if(typeof WebAssembly.Function==='function'){
  if(typeof __wasmDeniedId!=='undefined'){
   const signature={parameters:[],results:['i32']};
   for(const pair of [[rootWasm,111],[childWasm,222]]){
    const C=pair[0].Function,expected=pair[1]===__wasmDeniedId?'CompileError':'function';
    for(const call of [()=>new C(signature,()=>42),()=>Reflect.construct(C,[signature,()=>42],other.Object),()=>new (C.bind(null))(signature,()=>42),()=>new (new Proxy(C,{}))(signature,()=>42)]){
     let actual;try{const value=call();actual=typeof value;check(value()===42,'typed callback result')}catch(e){actual=e.name}
     check(actual===expected,'typed function compilation follows callee realm');
    }
   }
  }else{const f=new WebAssembly.Function({parameters:[],results:['i32']},()=>42);check(f()===42,'allowed typed function')}
 }
 console.log('web assembly realm policy ok');
})();
