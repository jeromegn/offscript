// Original byte encoder: two recursive groups contain the same top-reference
// function signature, paired with different struct types. The groups must keep
// separate canonical function IDs even though their host-call ABI is identical.
function u(n){const a=[];do{const b=n&127;n>>>=7;a.push(b|(n?128:0))}while(n);return a}
function vec(a){return u(a.length).concat(...a)}
function sec(k,a){return [k].concat(u(a.length),a)}
function str(s){return u(s.length).concat(Array.from(s,c=>c.charCodeAt(0)))}
function body(n){const a=[0,32,0,32,0,65,n,106,11];return u(a.length).concat(a)}
const sig=[96,1,127,2,127,127];
const bytes=new Uint8Array([0,97,115,109,1,0,0,0].concat(
 sec(1,vec([[78,2].concat(sig,[95,1,127,0]),[78,2].concat(sig,[95,1,126,0])])),
 sec(3,[2,0,2]),sec(7,vec([str('one').concat([0,0]),str('two').concat([0,1])])),
 sec(10,vec([body(1),body(2)]))));
const e=new WebAssembly.Instance(new WebAssembly.Module(bytes)).exports;
function check(v){if(!v)throw Error('recursive trampoline mapping')}
check(e.one(5).join(',')==='5,6');
check(e.two(5).join(',')==='5,7');
check(Reflect.apply(e.two,null,[7]).join(',')==='7,9');
const table=new WebAssembly.Table({element:'anyfunc',initial:2});
table.set(0,e.one);table.set(1,e.two);
check(table.get(0)===e.one&&table.get(1)===e.two);
check(table.get(1)(11).join(',')==='11,13');
console.log('recursive trampoline mappings');
