// Original binary encoder for the withdrawn try/catch/rethrow instructions.
// The lowering must preserve branch depths, payloads and exception identity.
function u(n){const a=[];do{const b=n&127;n=Math.floor(n/128);a.push(b|(n?128:0))}while(n);return a}
function sec(i,b){return [i].concat(u(b.length),b)}
function str(s){return u(s.length).concat(Array.from(s,c=>c.charCodeAt(0)))}
const functions=[];
function add(name,type,code){functions.push({name,type,code:[0].concat(code,[11])})}
add('tag_rethrow',0,[6,64,16,0,7,0,26,9,0,11]);
add('all_rethrow',0,[6,64,16,0,25,9,0,11]);
add('branch',2,[2,127,6,64,65,17,12,1,25,9,0,11,65,0,11]);
add('branch_if',3,[2,127,6,64,65,9,32,0,13,1,26,25,9,0,11,65,3,11]);
add('branch_table',3,[2,127,6,64,65,11,32,0,14,2,1,1,1,25,9,0,11,65,3,11]);
add('deep_rethrow',0,[6,64,16,0,7,0,26,2,64,9,1,11,11]);
add('nested',2,[6,127,6,64,16,0,25,9,0,11,65,0,7,0,11]);
add('own_label',2,[6,127,65,7,12,0,25,0,11]);
add('parameters',3,[32,0,6,3,65,1,106,7,0,11]);
add('trap',2,[6,127,0,25,65,1,11]);
add('gc_rethrow',0,[6,64,16,0,25,16,0,9,0,11]);
const types=[4,96,0,0,96,1,127,0,96,0,1,127,96,1,127,1,127];
let exports=[functions.length],code=[functions.length];
for(let i=0;i<functions.length;i++){exports.push(...str(functions[i].name),0,i+1);code.push(...u(functions[i].code.length),...functions[i].code)}
const bytes=new Uint8Array([0,97,115,109,1,0,0,0].concat(sec(1,types),sec(2,[2].concat(str('e'),str('callback'),[0,0],str('e'),str('tag'),[4,0,1])),sec(3,[functions.length].concat(functions.map(f=>f.type))),sec(7,exports),sec(10,code)));
function check(v){if(!v)throw Error('legacy exception assertion')}
check(WebAssembly.validate(bytes));const tag=new WebAssembly.Tag({parameters:['i32']});const exn=new WebAssembly.Exception(tag,[42]);let thrown=exn;let handlerMode=false,calls=0;
const f=new WebAssembly.Instance(new WebAssembly.Module(bytes),{e:{tag,callback(){if(typeof JAWSM!=='undefined')JAWSM.collectGarbage();if(handlerMode&&++calls===2)return;throw thrown}}}).exports;
for(const name of ['tag_rethrow','all_rethrow','deep_rethrow']){let caught;try{f[name]()}catch(e){caught=e}check(caught===exn)}
check(f.tag_rethrow.name==='1');check(f.branch()===17&&f.branch_if(1)===9&&f.branch_if(0)===3&&f.branch_table(0)===11&&f.branch_table(200)===11&&f.own_label()===7&&f.parameters(41)===42&&f.nested()===42);
handlerMode=true;let saved;try{f.gc_rethrow()}catch(e){saved=e}check(saved===exn&&calls===2);handlerMode=false;
const error=new Error('legacy JS exception'),stack=error.stack;thrown=error;
for(const name of ['tag_rethrow','all_rethrow','deep_rethrow','nested']){let caught;try{f[name]()}catch(e){caught=e}check(caught===error&&caught.stack===stack)}
let trapped=false;try{f.trap()}catch(e){trapped=e instanceof WebAssembly.RuntimeError}check(trapped);
(async()=>{const m=await WebAssembly.compile(bytes);check(new WebAssembly.Instance(m,{e:{tag,callback(){}}}).exports.parameters(41)===42);console.log('legacy exceptions and labels ok')})();
