// Original reproducible encoder: many tiny functions with a wide shared type.
// Wide host-entry adapters amplify native code despite tiny Wasm bodies.
function u(n) { const a=[]; do { const b=n&127; n=Math.floor(n/128); a.push(b|(n?128:0)); } while(n); return a; }
function sec(id, a) { return [id].concat(u(a.length), a); }
function name(s) { return u(s.length).concat(Array.from(s, c=>c.charCodeAt(0))); }
const count=512;
const types=[1,96,128,1].concat(Array(128).fill(127), [1,127]);
const functions=u(count).concat(Array(count).fill(0));
const exports=u(count), bodies=u(count);
for(let i=0;i<count;i++) {
  exports.push(...name('f'+i),0,...u(i));
  bodies.push(4,0,65,0,11);
}
const bytes=new Uint8Array([0,97,115,109,1,0,0,0].concat(
  sec(1,types),sec(3,functions),sec(7,exports),sec(10,bodies)));
let rejected=false;
try { new WebAssembly.Module(bytes); }
catch(e) { if(!(e instanceof WebAssembly.CompileError))throw e; rejected=true; }
if(typeof print==='function' && !rejected)throw new Error('native code budget was not enforced');
console.log('native code budget',WebAssembly.validate(bytes),true);
