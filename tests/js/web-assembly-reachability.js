// Original opcode encodings; validation must include bodies that cannot execute.
function u(n){const a=[];do{const b=n&127;n>>>=7;a.push(b|(n?128:0))}while(n);return a}
function sec(i,b){return [i,...u(b.length),...b]}
function body(b){return [...u(b.length+2),0,...b,11]}
function module(parts){return new Uint8Array([0,97,115,109,1,0,0,0,...parts.flat()])}
function check(v){if(!v)throw Error('Wasm reachability')}
// Export -> private function -> import. Another private body is unreachable.
const prefix=[sec(1,[1,96,0,1,127]),sec(2,[1,1,101,1,102,0,0]),sec(3,[3,0,0,0]),sec(7,[1,1,102,0,1])];
const bytes=module([...prefix,sec(10,[3,...body([16,2]),...body([16,0]),...body([0])])]);
let calls=0;
const e=new WebAssembly.Instance(new WebAssembly.Module(bytes),{e:{f(){calls++;return 37}}}).exports;
check(e.f()===37&&calls===1&&e.f.name==='1');
// A malformed dead body must fail eagerly, rather than being erased first.
const invalid=module([...prefix,sec(10,[3,...body([16,2]),...body([16,0]),...body([255])])]);
check(!WebAssembly.validate(invalid));
try{new WebAssembly.Module(invalid);check(false)}catch(e){check(e instanceof WebAssembly.CompileError)}
// A function held only in a global/element declaration still escapes to JS.
const reference=module([sec(1,[1,96,0,1,127]),sec(3,[2,0,0]),
  sec(6,[1,112,0,210,1,11]),sec(7,[1,1,103,3,0]),sec(9,[1,3,0,1,1]),
  sec(10,[2,...body([0]),...body([65,9])])]);
const g=new WebAssembly.Instance(new WebAssembly.Module(reference)).exports.g;
check(g.value()===9&&g.value.name==='1'&&g.value===g.value);
// Start is a root even when there are no exported functions.
const start=module([sec(1,[1,96,0,0]),sec(3,[2,0,0]),sec(6,[1,127,1,65,0,11]),
  sec(7,[1,1,103,3,0]),sec(8,[0]),sec(10,[2,...body([16,1]),...body([65,42,36,0])])]);
check(new WebAssembly.Instance(new WebAssembly.Module(start)).exports.g.value===42);
console.log('Wasm eager validation and reachable functions true');
