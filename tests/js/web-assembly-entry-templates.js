// Original binary encoder. Identical signatures have distinct callee relocations.
function u(n){const a=[];do{const b=n&127;n>>>=7;a.push(b|(n?128:0))}while(n);return a}
function s(n){const a=[];for(;;){const b=n&127;n>>=7;const end=(n===0&&!(b&64))||(n===-1&&(b&64));a.push(b|(end?0:128));if(end)return a}}
function sec(i,b){return [i,...u(b.length),...b]}
function body(b){return [...u(b.length+2),0,...b,11]}
function module(types,indices,bodies){const ex=[...u(indices.length)];for(let i=0;i<indices.length;i++){const n='f'+i;ex.push(n.length,...Array.from(n,c=>c.charCodeAt(0)),0,...u(i))}return new WebAssembly.Module(new Uint8Array([0,97,115,109,1,0,0,0,...sec(1,types),...sec(3,[...u(indices.length),...indices]),...sec(7,ex),...sec(10,[...u(bodies.length),...bodies.flat()])]))}
function check(v){if(!v)throw Error('entry relocation')}
// i32 unary goes through the general host entry, rather than the i32-pair pad.
const bodies=[];for(let i=0;i<40;i++)bodies.push(body([32,0,65,...s(i),106]));
const numeric=module([1,96,1,127,1,127],Array(40).fill(0),bodies);
const first=new WebAssembly.Instance(numeric).exports,second=new WebAssembly.Instance(numeric).exports;
for(let i=0;i<40;i++){check(first['f'+i](71)===71+i);check(second['f'+i](-10)===i-10)}
// A later module with the same signature must patch both module and function.
const later=new WebAssembly.Instance(module([1,96,1,127,1,127],[0,0],[body([32,0,65,...s(1000),106]),body([0])])).exports;
check(later.f0(12)===1012);try{later.f1(0);check(false)}catch(e){check(e instanceof WebAssembly.RuntimeError)}
const wide=new WebAssembly.Instance(module([2,96,1,126,1,126,96,1,125,1,125],[0,0,1,1],[body([32,0,66,1,124]),body([32,0,66,2,124]),body([32,0]),body([32,0])])).exports;
check(wide.f0(2n)===3n&&wide.f1(2n)===4n&&wide.f2(1.25)===1.25&&wide.f3(-2.5)===-2.5);
const multiple=new WebAssembly.Instance(module([1,96,0,2,127,127],[0,0],[body([65,1,65,2]),body([65,3,65,4])])).exports;
check(multiple.f0().join(',')==='1,2'&&multiple.f1().join(',')==='3,4');
const sentinel=Error('import identity'), originalStack=sentinel.stack;
const imported=new Uint8Array([0,97,115,109,1,0,0,0,...sec(1,[1,96,1,127,1,127]),...sec(2,[1,1,101,1,102,0,0]),...sec(3,[2,0,0]),...sec(7,[2,1,97,0,1,1,98,0,2]),...sec(10,[2,...body([32,0,16,0]),...body([32,0,16,0])])]);
const exceptional=new WebAssembly.Instance(new WebAssembly.Module(imported),{e:{f(){throw sentinel}}}).exports;
for(const f of [exceptional.a,exceptional.b]){try{f(1);check(false)}catch(e){check(e===sentinel&&e.stack===originalStack)}}
console.log('Wasm numeric host-entry templates true');
