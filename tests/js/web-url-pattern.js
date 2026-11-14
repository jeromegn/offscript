// URL Pattern Standard; expected stdout generated with pinned Node 24.16.0.
const componentNames=['protocol','username','password','hostname','port','pathname','search','hash'];
function describe(p){console.log(componentNames.map(k=>p[k]).join('|'),p.hasRegExpGroups);}
function result(p,input,base){const r=p.exec(input,base);console.log(p.test(input,base),r===null?null:componentNames.map(k=>k+':'+r[k].input+':'+Object.keys(r[k].groups).sort().map(n=>n+'='+String(r[k].groups[n])).join(',')).join('|'));}
let p=new URLPattern({pathname:'/api/:id'});describe(p);result(p,'https://example.com/api/42?q=1#x');result(p,{pathname:'/api/7'});result(p,{pathname:'/api/7/extra'});
for(const pathname of ['/foo/:bar?','/foo/:bar+','/foo/:bar*','/foo/*','/file/:name{.:ext}?','/{pre-:name-post}?']){p=new URLPattern({pathname});describe(p);for(const path of ['/foo','/foo/a/b','/file/a.txt','/pre-x-post'])result(p,{pathname:path});}
p=new URLPattern('http{s}?://{*.}?example.com/:id([0-9]+)');describe(p);result(p,'https://sub.example.com/123');result(p,'http://example.com/abc');
p=new URLPattern({protocol:'HTTPS:',username:'a b',password:'x:y',hostname:'Bücher.example',port:'443',pathname:'/a/../café',search:'?q=1',hash:'#hi'});describe(p);result(p,'https://a%20b:x%3Ay@xn--bcher-kva.example/caf%C3%A9?q=1#hi');
p=new URLPattern('../item/:id','https://example.com/dir/list');describe(p);result(p,'https://example.com/item/4');
p=new URLPattern({baseURL:'https://user:pass@example.com:8080/path?q=1#old',hash:'new'});describe(p);result(p,'https://other:info@example.com:8080/path?q=1#new');
p=new URLPattern({pathname:'/Foo/:id'}, {ignoreCase:true});describe(p);result(p,{pathname:'/foo/AbC'});
p=new URLPattern('https://example.com/Foo/:id',{ignoreCase:true});result(p,'https://example.com/foo/a');
p=new URLPattern('/Foo/:id','https://example.com',{ignoreCase:true});result(p,'https://example.com/foo/a');
p=new URLPattern({pathname:'/:id((?<inner>[a-z]+))'});describe(p);result(p,{pathname:'/abc'});
p=new URLPattern({hostname:'[\\:\\:AB\\::num]'});describe(p);result(p,'http://[::ab:1]/');
p=new URLPattern();console.log(p.test(),JSON.stringify(p.exec().inputs),typeof process==='undefined'?String(p):'[object URLPattern]');
const r=new URLPattern({pathname:'/x/:id'}).exec({pathname:'/x/7'});console.log(r.inputs[0].pathname,r.pathname.groups.id,Object.keys(r).join(','));
class SubPattern extends URLPattern{};p=new SubPattern({pathname:'/x'});console.log(p instanceof SubPattern,p instanceof URLPattern,p.test({pathname:'/x'}));
for(const f of [()=>URLPattern(),()=>new URLPattern('/foo'),()=>new URLPattern({pathname:'/:x/:x'}),()=>new URLPattern({pathname:'/(\\m)'}),()=>new URLPattern({hostname:'['}),()=>new URLPattern('https://a.test',undefined,{}),()=>new URLPattern({},undefined,{}),()=>URLPattern.prototype.test.call({},'https://a.test'),()=>Object.getOwnPropertyDescriptor(URLPattern.prototype,'pathname').get.call({})]){try{f();console.log('accepted')}catch(e){console.log(e.name)}}
const saved={URL,Pattern:URLPattern,push:Array.prototype.push,iterator:Array.prototype[Symbol.iterator],exec:RegExp.prototype.exec,test:RegExp.prototype.test,char:String.prototype.charCodeAt,normalize:String.prototype.normalize,then:Promise.prototype.then};
let isolated=true;
if(typeof process==='undefined'){try{
 globalThis.URL=function(){throw Error('URL')};Array.prototype.push=function(){throw Error('push')};Array.prototype[Symbol.iterator]=function(){throw Error('iterator')};RegExp.prototype.exec=function(){throw Error('exec')};RegExp.prototype.test=function(){throw Error('test')};String.prototype.charCodeAt=function(){throw Error('charCodeAt')};String.prototype.normalize=function(){throw Error('normalize')};Promise.prototype.then=function(){throw Error('then')};
 const safe=new saved.Pattern({hostname:'Bücher.example',pathname:'/item/:id'});isolated=safe.test('https://xn--bcher-kva.example/item/4');
}finally{globalThis.URL=saved.URL;Array.prototype.push=saved.push;Array.prototype[Symbol.iterator]=saved.iterator;RegExp.prototype.exec=saved.exec;RegExp.prototype.test=saved.test;String.prototype.charCodeAt=saved.char;String.prototype.normalize=saved.normalize;Promise.prototype.then=saved.then;}}
console.log('captured intrinsics',isolated);
if(typeof process==='undefined'){
 const q=new URLPattern({search:"a'b"});if(q.search!=='a%27b'||!q.test({search:"a'b"}))throw Error('special query encoding');
 const order=[];new URLPattern({get protocol(){order.push('protocol');return'https'},get pathname(){order.push('pathname');return'/'}},{get ignoreCase(){order.push('ignoreCase');return false}});if(order.join(',')!=='pathname,protocol,ignoreCase')throw Error('Web IDL conversion order');
 if(!new URLPattern({pathname:'123'}).test({pathname:123}))throw Error('USVString dictionary member');
 const ordered=new URLPattern({pathname:'/file/:name{.:ext}?'}).exec({pathname:'/file/a.txt'}).pathname.groups;if(Object.keys(ordered).join(',')!=='name,ext')throw Error('record key order');
 const groups=new URLPattern({pathname:'/:id'}).exec({pathname:'/x'}).pathname.groups;if(Object.getPrototypeOf(groups)!==Object.prototype)throw Error('record prototype');
 for(const target of [URLPattern,URLPattern.prototype])for(const key of Reflect.ownKeys(target)){const d=Object.getOwnPropertyDescriptor(target,key);for(const f of [d.value,d.get,d.set])if(typeof f==='function'&&!/\{ \[native code\] \}/.test(Function.prototype.toString.call(f)))throw Error('non-native '+String(key));}
}
if(typeof process==='undefined'){
 let observed=0;Object.defineProperty(Array.prototype,'0',{get(){observed++;return 99},set(){observed++},configurable:true});
 try{const params=new URLSearchParams('a=1&b=2');if(params.getAll('a')[0]!=='1')throw Error('private parameter writes');const pat=new URLPattern({pathname:'/x/:id'});if(!pat.test('https://a.test/x/1'))throw Error('private token writes');if(observed!==0)throw Error('observable array prototype');}
 finally{delete Array.prototype[0];}
}
console.log('native metadata and Web IDL semantics');

const many='/'+Array.from({length:32},(_,i)=>':key'+i).join('/');const manyInput='/'+Array.from({length:32},(_,i)=>String(i)).join('/');
p=new URLPattern({pathname:many});console.log('many groups',p.test({pathname:manyInput}),p.exec({pathname:manyInput}).pathname.groups.key31);
try{new URLPattern({pathname:many+'/:key1'});console.log('duplicate accepted')}catch(e){console.log('duplicate',e.name)}
if(typeof process==='undefined')for(const value of [new URL('https://example.com'),new URLSearchParams('a=1'),p]){try{structuredClone(value);throw Error('platform cloned')}catch(e){if(e.name!=='DataCloneError')throw e;}}
const originalPattern=URLPattern;globalThis.URLPattern=17;console.log('replace global',URLPattern);Object.defineProperty(globalThis,'URLPattern',{value:originalPattern,writable:true,configurable:true});console.log(new URLPattern({pathname:'/ok'}).test({pathname:'/ok'}));
