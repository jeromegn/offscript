// Original encoding: (i32,i32)->i32 enters a JS import, then loops forever
// inside a catch_all. Rust's fuel/epoch test enables the call below.
const binary=new Uint8Array([0,97,115,109,1,0,0,0,1,10,2,96,2,127,127,1,127,96,0,0,2,7,1,1,109,1,102,0,1,3,2,1,0,7,7,1,3,114,117,110,0,1,10,22,1,20,0,2,64,31,64,1,2,0,16,0,3,64,12,0,11,11,11,65,1,11]);
const interrupted=new WebAssembly.Instance(new WebAssembly.Module(binary),{m:{f(){console.log('ENTERED')}}}).exports;
if(globalThis.__wasmInterruptionTest){try{interrupted.run(0,0);console.log('WASM_CAUGHT')}catch(e){console.log('JS_CAUGHT')}}
else console.log('interruption fixture ready');
