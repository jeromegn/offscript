// Original opcode encoder: II forward -> JS import, add, and unreachable.
function u(n){var a=[];do{var b=n&127;n=Math.floor(n/128);a.push(b|(n?128:0))}while(n);return a}
function sec(id,b){return [id].concat(u(b.length),b)}
function str(s){var b=[];for(var i=0;i<s.length;i++)b.push(s.charCodeAt(i));return u(b.length).concat(b)}
function body(c){var b=[0].concat(c,[11]);return u(b.length).concat(b)}
var bytes=new Uint8Array([0,97,115,109,1,0,0,0].concat(sec(1,[1,96,2,127,127,1,127]),sec(2,[1].concat(str('env'),str('cb'),[0,0])),sec(3,[3,0,0,0]),sec(7,[3].concat(str('call'),[0,1],str('add'),[0,2],str('trap'),[0,3])),sec(10,[3].concat(body([32,0,32,1,16,0]),body([32,0,32,1,106]),body([0])))));
var e,traps=0,jobs=[];
function callback(a,b){
 if(this!==globalThis||arguments.length!==2||new.target!==undefined)throw Error('import call context');
 var sum=a+b;
 try{e.trap(0,0)}catch(error){if(!(error instanceof WebAssembly.RuntimeError))throw error;traps++}
 if(a+b!==sum)throw Error('reentrant context');
 if(a===1)Promise.resolve().then(function(){jobs.push('job');console.log('boundary jobs',jobs.join(','))});
 return sum+e.add(a,b);
}
// Whole-program regressions have no eval compiler. Linked CLI runs additionally
// probe direct eval inside the import callback, using original function source.
if(typeof globalThis.eval==='function') {
 var source=callback.toString().replace('var sum=a+b;',"var e=readExports();var sum=eval('a+b');").replace('if(a+b!==sum)',"if(eval('a+b')!==sum)").replace('traps++','bump()');
 var factory=globalThis.eval('(function(readExports,bump,jobs){return '+source+';})');
 callback=factory(function(){return e},function(){traps++},jobs);
}
e=new WebAssembly.Instance(new WebAssembly.Module(bytes),{env:{cb:callback}}).exports;
function* generator(){yield e.call(1,2);return e.call(3,4)}
var answer=e.call(4,5),g=generator(),first=g.next(),last=g.next();
var notConstructor=false;try{new e.call(0,0)}catch(error){notConstructor=error instanceof TypeError}
try{new (e.call.bind(null))(0,0);throw Error('bound constructor')}catch(error){if(!(error instanceof TypeError))throw error}
try{Reflect.construct(e.call,[0,0]);throw Error('reflect constructor')}catch(error){if(!(error instanceof TypeError))throw error}
try{new (new Proxy(e.call,{construct:function(){return {}}}))(0,0);throw Error('proxy constructor')}catch(error){if(!(error instanceof TypeError))throw error}
var sentinel={};try{e.call({valueOf:function(){throw sentinel}},0);throw Error('coercion')}catch(error){if(error!==sentinel)throw error}
if(answer!==18||first.value!==6||first.done||last.value!==14||!last.done||traps!==3||!notConstructor||jobs.length!==0)throw Error('boundary protocol');
console.log('boundary protocol',answer,first.value,last.value,traps,notConstructor);
