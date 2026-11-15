// Original core encoding: one imported zero-page memory, one empty function,
// and an active one-byte data segment. Initialization must trap, after the VM
// instance has been retained; no JavaScript start function is involved.
const bytes=new Uint8Array([0,97,115,109,1,0,0,0,1,4,1,96,0,0,2,9,1,1,101,1,109,2,1,0,1,3,2,1,0,10,4,1,2,0,11,11,7,1,0,65,0,11,1,42]);
const module=new WebAssembly.Module(bytes),memory=new WebAssembly.Memory({initial:0,maximum:1});
let trapped=0,limited=false;
for(let i=0;i<(typeof JAWSM!=='undefined'?300:2);i++){
 try{new WebAssembly.Instance(module,{e:{m:memory}});throw Error('missing initialization trap')}
 catch(e){if(e instanceof WebAssembly.RuntimeError)trapped++;else if(e instanceof WebAssembly.LinkError){limited=true;break}else throw e}
}
if(typeof JAWSM!=='undefined'&&(!limited||trapped!==256))throw Error('failed initialization escaped instance quota: '+trapped);
console.log('failed initialization is accounted',true);
