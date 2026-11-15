// Original reproducible encodings of modern try_table, throw and throw_ref.
function u(n){var r=[];do{var b=n&127;n=Math.floor(n/128);r.push(b|(n?128:0))}while(n);return r}
function v(a){var r=u(a.length);for(var x of a)r=r.concat(x);return r}
function text(s){return u(s.length).concat(Array.from(s,c=>c.charCodeAt(0)))}
function sec(id,a){return [id].concat(u(a.length),a)}
function type(p,r){return [96].concat(v(p.map(x=>[x])),v(r.map(x=>[x])))}
function exp(n,k,i){return text(n).concat([k],u(i))}
function code(a){return u(a.length+2).concat([0],a,[11])}
function mod(a){var b=[0,97,115,109,1,0,0,0];for(var s of a)b=b.concat(s);return new Uint8Array(b)}
function check(c,m){if(!c)throw Error(m)}
function raises(C,f){try{f()}catch(e){check(e instanceof C,'expected '+C.name+' got '+e);return e}throw Error('did not throw '+C.name)}
function moduleII(imported,body){return mod([sec(1,v([type([127,127],[127]),type([127],[])])),...(imported?[sec(2,v([text('m').concat(text('f'),[0,0]),text('m').concat(text('t'),[4,0,1])]))]:[]),sec(3,[1,0]),...(imported?[]:[sec(13,[1,0,1])]),sec(7,v([exp('run',0,imported?1:0),exp('tag',4,0)])),sec(10,v([code(body)]))])}
var jdesc=Object.getOwnPropertyDescriptor(WebAssembly,'JSTag');check(!jdesc.writable&&!jdesc.enumerable&&jdesc.configurable,'JSTag descriptor');
check(Object.getOwnPropertyDescriptor(WebAssembly,'compileStreaming').enumerable&&Object.getOwnPropertyDescriptor(WebAssembly,'instantiateStreaming').enumerable,'streaming descriptors');
var tag=new WebAssembly.Tag({parameters:['i32','i64','f32','f64','externref','anyfunc']});
var object={alive:1};var e=new WebAssembly.Exception(tag,[4294967295,18446744073709551615n,1.1,2.25,object,null],{traceStack:true});
check(e.is(tag)&&!e.is(new WebAssembly.Tag({parameters:[]})),'tag identity');
check(e.getArg(tag,0)===-1&&e.getArg(tag,1)===-1n&&e.getArg(tag,2)===Math.fround(1.1)&&e.getArg(tag,3)===2.25&&e.getArg(tag,4)===object&&e.getArg(tag,5)===null,'payload conversions');
check(typeof e.stack==='string'&&e.stack.length>0&&!Error.isError(e),'traceStack');
check(!Object.hasOwn(new WebAssembly.Exception(tag,[0,0n,0,0,null,null]),'stack'),'no traceStack');
raises(TypeError,()=>new WebAssembly.Exception(WebAssembly.JSTag,[object]));
raises(TypeError,()=>new WebAssembly.Exception(tag,[]));raises(TypeError,()=>new WebAssembly.Exception(tag,[0,0n,0,0,null,null],1));
raises(TypeError,()=>e.is({}));raises(TypeError,()=>e.getArg(new WebAssembly.Tag({parameters:[]}),0));raises(RangeError,()=>e.getArg(tag,7));
var own=new WebAssembly.Instance(new WebAssembly.Module(moduleII(false,[32,0,8,0]))).exports;
var thrown=raises(WebAssembly.Exception,()=>own.run(42,0));check(thrown.is(own.tag)&&thrown.getArg(own.tag,0)===42,'Wasm throw to JS');
var t=new WebAssembly.Tag({parameters:['i32']});var original=new WebAssembly.Exception(t,[73]);
// A typed JS callback throws; its public tag is caught by the author's handler.
var caught=new WebAssembly.Instance(new WebAssembly.Module(moduleII(true,[2,127,31,64,1,0,0,0,32,0,32,1,16,0,26,11,65,127,11])),{m:{t:t,f(){throw original}}}).exports;
check(caught.tag===t&&caught.run(1,2)===73,'JS Exception caught in Wasm');
var passthrough=new WebAssembly.Instance(new WebAssembly.Module(moduleII(true,[32,0,32,1,16,0])),{m:{t:t,f(){throw original}}}).exports;
check(raises(WebAssembly.Exception,()=>passthrough.run(0,0))===original,'exception identity through direct boundary');
var jsError=new Error('identity and stack'),stack=jsError.stack;
var jsThrow=new WebAssembly.Instance(new WebAssembly.Module(moduleII(true,[32,0,32,1,16,0])),{m:{t:t,f(){throw jsError}}}).exports;
check(raises(Error,()=>jsThrow.run(0,0))===jsError&&jsError.stack===stack,'ordinary JS throw identity');
// Trap is not a language exception, even with a catch_all handler.
var traps=new WebAssembly.Instance(new WebAssembly.Module(moduleII(false,[2,64,31,64,1,2,0,0,11,11,65,1]))).exports;
raises(WebAssembly.RuntimeError,()=>traps.run(0,0));
// JSTag is a single externref parameter. A generic (non-II) callback throws it.
var jt=mod([sec(1,v([type([],[]),type([111],[]),type([],[111])])),sec(2,v([text('m').concat(text('f'),[0,0]),text('m').concat(text('t'),[4,0,1])])),sec(3,[1,2]),sec(7,v([exp('run',0,1)])),sec(10,v([code([2,111,31,64,1,0,0,0,16,0,11,208,111,11])]))]);
var j=new WebAssembly.Instance(new WebAssembly.Module(jt),{m:{t:WebAssembly.JSTag,f(){throw object}}}).exports;
check(j.run()===object,'JSTag catch');
// Save an exception reference in a Wasm global across an explicit collection.
var saved=mod([sec(1,v([type([],[]),type([127],[])])),sec(2,v([text('m').concat(text('f'),[0,0]),text('m').concat(text('t'),[4,0,1])])),sec(3,[2,0,0]),sec(6,[1,105,1,208,105,11]),sec(7,v([exp('save',0,1),exp('raise',0,2)])),sec(10,v([code([2,105,31,64,1,3,0,16,0,11,0,11,36,0]),code([35,0,10])]))]);
var savedInstance=new WebAssembly.Instance(new WebAssembly.Module(saved),{m:{t:t,f(){throw original}}}).exports;
savedInstance.save();if(typeof JAWSM!=='undefined')JAWSM.collectGarbage();else if(typeof gc==='function')gc();
check(raises(WebAssembly.Exception,()=>savedInstance.raise())===original,'saved exception identity across GC');
check(WebAssembly.Module.exports(new WebAssembly.Module(moduleII(false,[32,0,8,0])))[1].kind==='tag','tag reflection');
check(/\[native code\]/.test(WebAssembly.Exception.toString())&&/\[native code\]/.test(WebAssembly.compileStreaming.toString()),'native builtins');
console.log('exceptions, JSTag and GC identity true');
