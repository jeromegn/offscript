// Original binary section/opcode encoding; the packed i16 array and all
// signatures can be reproduced from this file, without an external assembler.
function u(n){const a=[];do{const b=n&127;n=Math.floor(n/128);a.push(b|(n?128:0))}while(n);return a}
function sec(k,b){return [k].concat(u(b.length),b)}
function text(s){return u(s.length).concat(Array.from(s,c=>c.charCodeAt(0)))}
function sig(p,r){return [96].concat(u(p.length),p.flat(),u(r.length),r.flat())}
const arr=[99,0],ext=[111],i32=[127];
const types=[[94,119,1],sig([arr,i32,i32],[[100,111]]),sig([ext,arr,i32],[i32]),sig([i32],[arr]),sig([arr,i32],[i32]),sig([arr,i32,i32],[])];
let ts=[types.length];for(const t of types)ts.push(...t);
const imports=[2].concat(text('wasm:js-string'),text('fromCharCodeArray'),[0,1],text('wasm:js-string'),text('intoCharCodeArray'),[0,2]);
const functions=[['from',0],['into',1],['create',2],['get',3],['set',4]];let exports=[functions.length];for(const f of functions)exports.push(...text(f[0]),0,f[1]);
let code=[3];for(const instructions of [[32,0,251,7,0],[32,0,32,1,251,13,0],[32,0,32,1,32,2,251,14,0]]){const body=[0].concat(instructions,[11]);code.push(...u(body.length),...body)}
const bytes=new Uint8Array([0,97,115,109,1,0,0,0].concat(sec(1,ts),sec(2,imports),sec(3,[3,3,4,5]),sec(7,exports),sec(10,code)));
function check(v){if(!v)throw Error('string array assertion')}
function trap(f){let hit=false;try{f()}catch(e){hit=e instanceof WebAssembly.RuntimeError}check(hit)}
const options={builtins:['js-string']};check(WebAssembly.validate(bytes,options));const module=new WebAssembly.Module(bytes,options);check(WebAssembly.Module.imports(module).length===0);const f=new WebAssembly.Instance(module).exports;
const a=f.create(8);check(f.into('A\uD800\u{1f600}',a,2)===4);check(f.get(a,2)===65&&f.get(a,3)===0xd800&&f.get(a,4)===0xd83d&&f.get(a,5)===0xde00);
check(f.from(a,2,6)==='A\uD800\u{1f600}'&&f.from(a,8,8)===''&&f.into('',a,8)===0);
f.set(a,0,0xffff);check(f.from(a,0,1)==='\uffff');
for(const bad of [()=>f.from(null,0,0),()=>f.from(a,-1,0),()=>f.from(a,7,2),()=>f.from(a,0,-1),()=>f.into(null,a,0),()=>f.into('x',null,0),()=>f.into('x',a,8),()=>f.into('x',a,-1)])trap(bad);
if(typeof JAWSM!=='undefined')JAWSM.collectGarbage();check(f.from(a,2,6)==='A\uD800\u{1f600}');
console.log('packed i16 string builtins ok');
