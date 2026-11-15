// The embedding unit test also runs this in a compiler-disabled Engine.
var disabled=typeof __engineCompilerDisabled!=='undefined'&&__engineCompilerDisabled;
var bytes=new Uint8Array([0,97,115,109,1,0,0,0]);
var rejected=false;
try{new WebAssembly.Module(bytes)}catch(e){if(!(e instanceof WebAssembly.CompileError))throw e;rejected=true}
if(rejected!==disabled||!WebAssembly.validate(bytes))throw Error('compiler policy');
console.log('compiler policy',WebAssembly.validate(bytes),rejected===disabled);
