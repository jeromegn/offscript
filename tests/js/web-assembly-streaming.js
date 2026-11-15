// The empty core module is its eight-byte magic/version header; no assembler.
(async function(){
 const bytes=new Uint8Array([0,97,115,109,1,0,0,0]);
 function response(options){return new Response(bytes,options||{headers:{'Content-Type':'application/wasm'}})}
 function check(c,m){if(!c)throw Error(m)}
 async function reject(C,p){try{await p}catch(e){check(e instanceof C,'expected '+C.name+' got '+e);return e}throw Error('did not reject '+C.name)}
 check(WebAssembly.compileStreaming.length===1&&WebAssembly.instantiateStreaming.length===1,'length');
 let r=response(),module=await WebAssembly.compileStreaming(r);check(module instanceof WebAssembly.Module&&r.bodyUsed,'compile Response');
 let pair=await WebAssembly.instantiateStreaming(Promise.resolve(response()),{});check(pair.module instanceof WebAssembly.Module&&pair.instance instanceof WebAssembly.Instance,'instantiate promise');
 for(const mime of ['Application/Wasm','application/wasm; charset=utf-8','text/plain','']){let r=response({headers:{'Content-Type':mime}});await reject(TypeError,WebAssembly.compileStreaming(r));check(!r.bodyUsed,'MIME check before consumption')}
 await WebAssembly.compileStreaming(response({status:201,headers:{'Content-Type':'application/wasm'}}));
 for(const status of [301,404,500])await reject(TypeError,WebAssembly.compileStreaming(response({status,headers:{'Content-Type':'application/wasm'}})));
 await reject(TypeError,WebAssembly.compileStreaming(Response.error()));
 await reject(WebAssembly.CompileError,WebAssembly.compileStreaming(new Response(null,{status:204,headers:{'Content-Type':'application/wasm'}})));
 await reject(TypeError,WebAssembly.compileStreaming({arrayBuffer(){return Promise.resolve(bytes.buffer)}}));
 let untouched=false;await reject(TypeError,WebAssembly.instantiateStreaming({get then(){untouched=true;throw Error('then')}},1));check(!untouched,'imports checked before source');
 let invalidImports=response();await reject(TypeError,WebAssembly.instantiateStreaming(invalidImports,null));check(!invalidImports.bodyUsed,'bad imports do not consume body');
 const failure=new Error('promise rejection');check(await reject(Error,WebAssembly.compileStreaming(Promise.reject(failure)))===failure,'promise identity');
 let chunks=0;let streamed=new Response(new ReadableStream({pull(c){if(chunks===2)c.close();else c.enqueue(bytes.slice(chunks++*4,chunks*4))}}),{headers:{'Content-Type':'application/wasm'}});
 await WebAssembly.compileStreaming(streamed);check(chunks===2&&streamed.bodyUsed,'stream bridge');
 // Branded private state must win over public overrides.
 let replaced=response();Object.defineProperties(replaced,{arrayBuffer:{value(){throw failure}},headers:{get(){throw failure}},status:{get(){throw failure}},body:{get(){throw failure}}});
 if(typeof JAWSM!=='undefined')await WebAssembly.compileStreaming(replaced);else check(await reject(Error,WebAssembly.compileStreaming(replaced))===failure,'Node getter behavior');
 let used=response();await used.arrayBuffer();await reject(TypeError,WebAssembly.compileStreaming(used));
 let locked=response(),reader=locked.body.getReader();await reject(TypeError,WebAssembly.compileStreaming(locked));reader.releaseLock();
 let errorStream=new Response(new ReadableStream({start(c){c.error(failure)}}),{headers:{'Content-Type':'application/wasm'}});
 check(await reject(Error,WebAssembly.compileStreaming(errorStream))===failure,'stream error identity');
 if(typeof JAWSM!=='undefined'){
  let cancelled=false,large=new Response(new ReadableStream({pull(c){c.enqueue(new Uint8Array(8388609))},cancel(){cancelled=true}}),{headers:{'Content-Type':'application/wasm'}});
  await reject(WebAssembly.CompileError,WebAssembly.compileStreaming(large));check(cancelled,'quota cancels reader');
 }
 console.log('streaming Response, MIME and body bridge true');
})().catch(e=>{console.log('FAILED',String(e));throw e});
