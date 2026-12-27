// Fetch's object and promise state machines, compiled into the shared runtime.
// Original implementation. Native Wasm owns validation and all byte paths.
(function(){
'use strict';
const streamStateOp=__es.streams_state;let op;
const create=Object.create, getPrototype=Object.getPrototypeOf, ObjectProto=Object.prototype;
const ownNames=Object.getOwnPropertyNames, getDescriptor=Object.getOwnPropertyDescriptor;
const hasOwn=ObjectProto.hasOwnProperty;
const defineIntrinsic=Object.defineProperty, setPrototype=Object.setPrototypeOf;
const call0=__es.call0, call1=__es.call1, call2=__es.call2, index=__es.define_array_data_property;
const newPromise=__es.promise_new, fulfill=__es.promise_fulfill, resolvePromise=__es.promise_resolve, rejectPromise=__es.promise_reject;
const promiseResolve=__es.promise_resolve_intrinsic, performThen=__es.promise_perform_then;
const abortOp=__es.streams_abort, parse=JSON.parse, stringify=JSON.stringify;
const TypeErrorCtor=TypeError, RangeErrorCtor=RangeError, Uint8ArrayCtor=Uint8Array;
const tag=Symbol.toStringTag, iteratorSymbol=Symbol.iterator;
function define(o,k,d){setPrototype(d,null);return defineIntrinsic(o,k,d)}

const TOKEN_LUT=new Uint8ArrayCtor(128);
(function(){
 const extra="!#$%&'*+-.^_`|~";
 for(let i=0;i<extra.length;i++){const c=extra.charCodeAt(i);TOKEN_LUT[c]=c}
 for(let c=48;c<=57;c++)TOKEN_LUT[c]=c;
 for(let c=97;c<=122;c++)TOKEN_LUT[c]=c;
 for(let c=65;c<=90;c++)TOKEN_LUT[c]=c+32;
})();
function fastHeaderName(s){
 const n=s.length;
 if(n===0)return undefined;
 let upper=false;
 for(let i=0;i<n;i++){
  const c=s.charCodeAt(i);
  if(c>=128)return undefined;
  const m=TOKEN_LUT[c];
  if(m===0)return undefined;
  if(m!==c)upper=true;
 }
 return upper?s.toLowerCase():s;
}
function isHttpSpace(c){return c===32||c===9||c===10||c===13}
function fastHeaderValue(s){
 if(s==='text/html; charset=UTF-8'||s==='application/json'||s==='text/plain;charset=UTF-8'||
    s==='text/plain; charset=UTF-8'||s==='application/json; charset=UTF-8')return s;
 const n=s.length;
 let start=0,end=n;
 while(start<end){
  const c=s.charCodeAt(start);
  if(c>255)return undefined;
  if(!isHttpSpace(c))break;
  start++;
 }
 while(end>start){
  const c=s.charCodeAt(end-1);
  if(c>255)return undefined;
  if(!isHttpSpace(c))break;
  end--;
 }
 for(let i=start;i<end;i++){
  const c=s.charCodeAt(i);
  if(c>255||c===0||c===10||c===13)return undefined;
 }
 return start===0&&end===n?s:s.slice(start,end);
}

let classes;
// Set by the VM HTTP bridge (`vmEgress(_, 2)`): string bodies turned into
// streams keep their text for `vmEgress`, and `vmUnwrap` materializes lazy
// `VmRequest` instances when passed to `Request` or `fetch`.
let vmStash=false, vmUnwrap, vmTextual;
const EMPTY_HDRS=[], TEXT_HDRS=['content-type','text/plain;charset=UTF-8'], JSON_HDRS=['content-type','application/json'], HTML_HDRS=['content-type','text/html; charset=UTF-8'];
const EMPTY_REQ_INIT=create(null);EMPTY_REQ_INIT.present=false;

function initialize(){
if(classes!==undefined)return classes;
const hostTransport=undefined;
const browserRules=op(75,undefined,undefined);

const cacheValues=['default','no-store','reload','no-cache','force-cache','only-if-cached'],credentialValues=['omit','same-origin','include'],modeValues=['navigate','same-origin','no-cors','cors'],redirectValues=['follow','error','manual'],priorityValues=['high','low','auto'],duplexValues=['half'];
const policyValues=['','no-referrer','no-referrer-when-downgrade','origin','origin-when-cross-origin','same-origin','strict-origin','strict-origin-when-cross-origin','unsafe-url'];
function rejected(e){const p=newPromise();rejectPromise(p,e);return p}
function resolved(v){const p=newPromise();if((typeof v!=='object'&&typeof v!=='function')||v===null)fulfill(p,v);else resolvePromise(p,v);return p}
function chain(p,ok,bad){const q=newPromise();performThen(p,ok,bad,q,undefined,undefined);return q}
function react(p,ok,bad){performThen(p,ok,bad,undefined,undefined,undefined)}
function probe(v){
 let s=op(70,v,undefined);
 if(s===undefined&&vmUnwrap!==undefined&&typeof v==='object'&&v!==null){const u=vmUnwrap(v);if(u!==undefined)s=op(70,u,undefined)}
 return s;
}
function state(v,kind){const s=probe(v);if(s===undefined||(kind!==undefined&&s.kind!==kind))op(47,'Incompatible Fetch receiver',undefined);return s}
function streamState(v){const s=streamStateOp(v,undefined);return s!==undefined&&s.kind==='readable'?s:undefined}
let streamMethods, ReadableProto, ByteControllerProto, retiredReader, retiredReaderState, HeadersProto, HeadersIter, ResponseProto;
function streamMethod(n){if(streamMethods===undefined)streamMethods=create(null);if(streamMethods[n]===undefined)streamMethods[n]=op(16,n,undefined);return streamMethods[n]}
function invokeStream(n,self,arg){return call1(streamMethod(n),self,arg)}
function ensureStreamProtos(){
 if(ReadableProto===undefined){
  streamMethod(10);
  ReadableProto=op(34,7,undefined).prototype;
  ByteControllerProto=op(34,11,undefined).prototype;
  retiredReader=create(null);
  retiredReaderState=streamStateOp(retiredReader,{kind:'reader',stream:undefined,requests:{items:null,sizes:null,head:0,tail:0,total:0,count:0,unit:1},closed:undefined,onClose:undefined,onError:undefined});
 }
}
function isNativeHeaders(h){
 if(typeof h!=='object'||h===null)return false;
 if(HeadersProto===undefined){
  HeadersProto=getPrototype(op(0,undefined,0));
  HeadersIter=HeadersProto[iteratorSymbol];
 }
 return getPrototype(h)===HeadersProto&&h[iteratorSymbol]===HeadersIter;
}
function lazyTextPull(controller){
 const cs=streamStateOp(controller,undefined);
 const text=cs.source;
 cs.stream.lazyText=undefined;
 cs.stream.vmText=undefined;
 const inner=streamState(op(12,op(7,text,undefined),undefined)).c;
 cs.pull=inner.pull;
 cs.cancel=inner.cancel;
 cs.source=inner.source;
 return call1(inner.pull,inner.source,controller);
}
function makeLazyTextStream(text,isUsed){
 ensureStreamProtos();
 const stream=create(ReadableProto),controller=create(ByteControllerProto);
 const s=streamStateOp(stream,{
  kind:'readable',
  status:isUsed?'closed':'readable',
  error:undefined,
  reader:isUsed?retiredReader:undefined,
  readerState:isUsed?retiredReaderState:undefined,
  disturbed:isUsed,
  c:undefined,
  lazyText:isUsed?undefined:text,
  vmText:(!isUsed&&vmStash)?text:undefined
 });
 s.c=streamStateOp(controller,{
  kind:'byteController',
  object:controller,
  stream:s,
  bytes:true,
  internal:true,
  fetchRelease:undefined,
  queue:{head:null,tail:null,total:0,count:0},
  pending:{head:null,tail:null,total:0,count:0},
  byob:null,
  auto:undefined,
  hwm:0,
  size:undefined,
  source:isUsed?undefined:text,
  pull:isUsed?undefined:lazyTextPull,
  cancel:undefined,
  started:true,
  pulling:false,
  pullAgain:false,
  closeRequested:false,
  onPullOk:undefined,
  onPullErr:undefined
 });
 return stream;
}
function retireLazyStream(ss){
 ensureStreamProtos();
 ss.lazyText=undefined;
 ss.vmText=undefined;
 ss.status='closed';
 ss.disturbed=true;
 ss.reader=retiredReader;
 ss.readerState=retiredReaderState;
 const c=ss.c;
 c.pull=undefined;
 c.cancel=undefined;
 c.source=undefined;
 c.onPullOk=undefined;
 c.onPullErr=undefined;
}
function unusable(b){if(b===null)return false;if(b.stream!==undefined){const s=streamState(b.stream);return s.disturbed||s.reader!==undefined}return b.used}
function used(b){return b!==null&&(b.stream!==undefined?streamState(b.stream).disturbed:b.used)}
function body(source,stream,type){return {source:source,stream:stream,type:type,used:false,known:source!==undefined,length:undefined,fetchCell:undefined}}
function bodyValue(v,limit=undefined){
 if(v===null||v===undefined||streamState(v)!==undefined)return v;
 // Node accepts async iterable request and response bodies. Preserve the
 // standard BodyInit conversions in other realms and for non-iterables.
 if(typeof v==='object'&&__es.node_core!==undefined){
  const method=v[Symbol.asyncIterator];
  if(typeof method==='function')return __es.node_core.iterableBody(call0(method,v));
 }
 return op(37,v,limit);
}
function extract(v,uploadLimit){
 if(v===null||v===undefined)return null;
 if(typeof v==='string')return body(v,undefined,'text/plain;charset=UTF-8');
 const ss=streamState(v);
 if(ss!==undefined){if(ss.disturbed||ss.reader!==undefined)op(47,'Body stream is disturbed or locked',undefined);return body(undefined,v,null)}
 const blob=op(uploadLimit===undefined?7:93,v,uploadLimit);return body(blob,undefined,op(11,blob,undefined)||null);
}
function bodyStream(b){
 if(b===null)return null;
 if(b.stream===undefined){
  if(!b.used&&b.fetchCell!==undefined){const cell=b.fetchCell;b.stream=fetchStream(cell);b.source=undefined;cell.body=undefined;watchFetchStream(b.stream,cell);b.fetchCell=undefined;return b.stream}
  const src=b.source;
  b.source=undefined;
  if(typeof src==='string'){
   b.stream=makeLazyTextStream(src,b.used);
   return b.stream;
  }
  b.stream=op(12,op(7,b.used?'':src,undefined),undefined);
  if(b.used){const ss=streamState(b.stream);invokeStream(10,ss.c.object,undefined);invokeStream(0,b.stream,undefined);ss.disturbed=true}
 }
 return b.stream;
}
function copyBody(b){if(b===null)return null;if(b.fetchCell!==undefined&&b.stream===undefined)bodyStream(b);if(unusable(b))op(47,'Body is disturbed or locked',undefined);if(b.stream===undefined){const clone=body(b.source,undefined,b.type);clone.length=b.length;clone.fetchCell=b.fetchCell;return clone;}const pair=op(41,b.stream,function(value){return op(42,value,undefined)});b.stream=pair[0];const clone=body(undefined,pair[1],b.type);clone.known=b.known;clone.length=b.length;clone.fetchCell=b.fetchCell;return clone}
function ensureResponseHeaders(s){
 let h=s.hdrs;
 if(h===undefined){
  h=op(0,undefined,4);
  if(s.singleK!==undefined){op(3,h,[s.singleK,s.singleV]);s.singleK=undefined;s.singleV=undefined}
  if(s.defaultCt!==undefined){op(3,h,['content-type',s.defaultCt]);s.defaultCt=undefined}
  s.hdrs=h;
 }
 return h;
}
const responseStateProto=create(null);
define(responseStateProto,'headers',{
 get(){return ensureResponseHeaders(this)},
 set(v){this.hdrs=v},
 configurable:true
});
function mime(s){
 if(s.kind===0)return op(2,s.headers,'content-type');
 if(s.hdrs===undefined){
  const m=s.singleK==='content-type'?s.singleV:s.defaultCt;
  return m!==undefined?op(30,m,undefined):null;
 }
 return op(2,s.hdrs,'content-type');
}
function convert(source,kind,s){
 if(kind===0)return op(6,typeof source==='string'?op(5,source,undefined):source,0);
 if(kind===1)return op(6,source,1);
 if(kind===2)return op(6,source,2);
 if(kind===3)return op(8,source,mime(s));
 if(kind===4)return op(10,op(6,source,2),mime(s));
 return call1(parse,undefined,op(6,typeof source==='string'?op(5,source,undefined):source,0));
}
function consume(self,kind){
 let s,b;
 try{s=state(self);b=s.body;if(b!==null&&!b.known&&b.stream===undefined&&b.fetchCell!==undefined)bodyStream(b);if(unusable(b))op(47,'Body is disturbed or locked',undefined);if(b===null)return resolved(convert('',kind,s));b.used=true;
  if(b.stream===undefined){const source=b.source;b.source=undefined;const cell=b.fetchCell;try{if(cell!==undefined&&cell.aborted)throw cell.error;return resolved(convert(source,kind,s))}finally{if(cell!==undefined){finishFetch(cell);b.fetchCell=undefined}}}
  const ss=streamState(b.stream),lt=ss.lazyText;
  if(lt!==undefined&&!ss.disturbed&&ss.reader===undefined&&ss.status==='readable'){
   retireLazyStream(ss);
   return resolved(convert(lt,kind,s));
  }
 }catch(e){return rejected(e)}
 let builder=op(14,undefined,undefined);
 const promise=op(33,b.stream,function(chunk){op(14,builder,chunk)});
 return chain(promise,function(){const blob=op(15,builder,undefined);builder=undefined;return convert(blob,kind,s)},function(e){builder=undefined;throw e});
}

function bodyAccess(self,which){const b=state(self).body;return which===0?bodyStream(b):used(b)}
function installBody(proto){
 const names=['text','arrayBuffer','bytes','blob','formData','json'];
 for(let i=0;i<names.length;i++)define(proto,names[i],{value:op(43,i,undefined),writable:true,configurable:true,enumerable:true});
 define(proto,'body',{get:op(43,6,undefined),enumerable:true,configurable:true});
 define(proto,'bodyUsed',{get:op(43,7,undefined),enumerable:true,configurable:true});
}

function initBody(s,value,uploadLimit=undefined){
 s.body=extract(value,uploadLimit);
 if(s.body!==null&&s.body.type!==null){
  if(s.kind===1){
   if(s.hdrs===undefined){
    if(s.singleK!=='content-type')s.defaultCt=s.body.type;
   }else if(op(2,s.hdrs,'content-type')===null){
    op(3,s.hdrs,['content-type',s.body.type]);
   }
  }else if(op(2,s.headers,'content-type')===null){
   op(3,s.headers,['content-type',s.body.type]);
  }
 }
}
function requestRecord(){return {kind:0,priority:0,url:'',urlRecord:undefined,scheme:'',method:'GET',headers:undefined,body:null,signal:undefined,mode:'cors',credentials:'same-origin',cache:'default',redirect:'follow',referrer:'about:client',referrerPolicy:'',integrity:'',keepalive:false,duplex:'half',destination:'',isReloadNavigation:false,isHistoryNavigation:false}}
function copyRequest(s){return {kind:0,priority:s.priority,url:s.url,urlRecord:s.urlRecord,scheme:s.scheme,method:s.method,headers:s.headers,body:s.body,signal:s.signal,mode:s.mode,credentials:s.credentials,cache:s.cache,redirect:s.redirect,referrer:s.referrer,referrerPolicy:s.referrerPolicy,integrity:s.integrity,keepalive:s.keepalive,duplex:s.duplex,destination:s.destination,isReloadNavigation:s.isReloadNavigation,isHistoryNavigation:s.isHistoryNavigation}}
function readRequestInit(init,directFetch){
 if(init===undefined||init===null)return EMPTY_REQ_INIT;
 const d=(typeof init==='object'||typeof init==='function')?init:op(44,init,undefined);
 if(d===undefined)return EMPTY_REQ_INIT;
 const o=create(null);o.present=false;
 let v;
 if((v=d.body)!==undefined){o.present=true;if(hostTransport!==undefined&&v!==null&&streamState(v)===undefined){const n=op(95,undefined,undefined);if(n>=0)o.snapshotLimit=n}o.body=directFetch&&typeof v==='string'?v:bodyValue(v,o.snapshotLimit)}
 if((v=d.cache)!==undefined){o.present=true;o.cache=(v==='default'||v==='no-store'||v==='reload'||v==='no-cache'||v==='force-cache'||v==='only-if-cached')?v:op(45,v,cacheValues)}
 if((v=d.credentials)!==undefined){o.present=true;o.credentials=(v==='same-origin'||v==='omit'||v==='include')?v:op(45,v,credentialValues)}
 if((v=d.duplex)!==undefined){o.present=true;o.duplex=v==='half'?v:op(45,v,duplexValues)}
 if((v=d.headers)!==undefined){o.present=true;if(!browserRules&&isNativeHeaders(v))o.nativeHeaders=v;else o.headers=op(36,v,undefined)}
 if((v=d.integrity)!==undefined){o.present=true;o.integrity=typeof v==='string'?v:op(30,v,undefined)}
 if((v=d.keepalive)!==undefined){o.present=true;o.keepalive=!!v}
 if((v=d.method)!==undefined){o.present=true;if(v==='GET'||v==='POST'||v==='HEAD'||v==='PUT'||v==='DELETE'||v==='PATCH'||v==='OPTIONS'){o.method=v;o.normMethod=true}else o.method=op(18,v,undefined)}
 if((v=d.mode)!==undefined){o.present=true;o.mode=(v==='cors'||v==='same-origin'||v==='no-cors'||v==='navigate')?v:op(45,v,modeValues)}
 if((v=d.priority)!==undefined){o.present=true;o.priority=(v==='auto'||v==='high'||v==='low')?v:op(45,v,priorityValues)}
 if((v=d.redirect)!==undefined){o.present=true;o.redirect=(v==='follow'||v==='error'||v==='manual')?v:op(45,v,redirectValues)}
 if((v=d.referrer)!==undefined){o.present=true;o.referrer=(v===''||v==='about:client')?v:op(5,v,undefined)}
 if((v=d.referrerPolicy)!==undefined){o.present=true;o.referrerPolicy=(v===''||v==='no-referrer'||v==='strict-origin-when-cross-origin'||v==='same-origin'||v==='origin'||v==='origin-when-cross-origin'||v==='strict-origin'||v==='no-referrer-when-downgrade'||v==='unsafe-url')?v:op(45,v,policyValues)}
 if((v=d.signal)!==undefined){o.present=true;if(v!==null)abortOp(2,v,undefined);o.signal=v}
 if((v=d.window)!==undefined){o.present=true;o.window=v}
 return o;
}
class Request {
 constructor(input,init=undefined,directFetch=undefined){
  if(arguments.length===0)op(47,'Request input is required',undefined);let original=probe(input);if(original!==undefined&&original.kind!==0)original=undefined;
  const inputString=original===undefined?op(5,input,undefined):undefined;const bounded=hostTransport!==undefined&&directFetch===ignoreFailure;const o=readRequestInit(init,bounded);const url=original===undefined?op(hostTransport===undefined?20:88,inputString,undefined):undefined;const s=original===undefined?requestRecord():copyRequest(original);
  if(url!==undefined){s.url=url[0];s.scheme=url[1];s.urlRecord=url[4];if(url[2]!==''||url[3]!=='')op(47,'Request URL contains credentials',undefined)}
  if(o.present){
   if(o.window!==undefined&&o.window!==null)op(47,'window must be null',undefined);
   if(o.mode==='navigate')op(47,'navigate mode is not constructible',undefined);
   s.referrer='about:client';s.referrerPolicy='';
   if(o.cache!==undefined)s.cache=o.cache;
   if(o.credentials!==undefined)s.credentials=o.credentials;
   if(o.integrity!==undefined)s.integrity=o.integrity;
   if(o.keepalive!==undefined)s.keepalive=o.keepalive;
   if(o.mode!==undefined)s.mode=o.mode;
   if(o.redirect!==undefined)s.redirect=o.redirect;
   if(o.referrerPolicy!==undefined)s.referrerPolicy=o.referrerPolicy;
   if(s.cache==='only-if-cached'&&s.mode!=='same-origin')op(47,'only-if-cached requires same-origin',undefined);
   if(o.referrer!==undefined){if(o.referrer===''||o.referrer==='about:client')s.referrer=o.referrer;else{s.referrer=op(hostTransport===undefined?20:88,o.referrer,undefined)[0]}}
   if(o.priority!==undefined)s.priority=o.priority==='high'?2:o.priority==='low'?4:0;
   if(o.method!==undefined)s.method=o.normMethod?o.method:op(19,o.method,undefined);
   if(s.mode==='no-cors'&&s.method!=='GET'&&s.method!=='HEAD'&&s.method!=='POST')op(47,'Method is not safelisted',undefined);
   s.headers=o.nativeHeaders!==undefined?op(28,o.nativeHeaders,s.mode==='no-cors'?3:2):o.headers!==undefined?op(35,o.headers,s.mode==='no-cors'?3:2):original!==undefined?op(28,original.headers,s.mode==='no-cors'?3:2):op(0,undefined,s.mode==='no-cors'?3:2);
  }else{
   if(s.cache==='only-if-cached'&&s.mode!=='same-origin')op(47,'only-if-cached requires same-origin',undefined);
   if(s.mode==='no-cors'&&s.method!=='GET'&&s.method!=='HEAD'&&s.method!=='POST')op(47,'Method is not safelisted',undefined);
   s.headers=original!==undefined?op(28,original.headers,s.mode==='no-cors'?3:2):op(0,undefined,2);
  }
  const signal=o.present&&o.signal!==undefined?o.signal:original===undefined?null:original.signal;
  s.signal=bounded&&signal===null?undefined:op(17,signal,undefined);
  const supplied=o.present&&o.body!==undefined&&o.body!==null;
  if(!supplied&&original===undefined){s.body=null;op(70,this,s);return}
  if((s.method==='GET'||s.method==='HEAD')&&(supplied||(original!==undefined&&original.body!==null)))op(47,'GET/HEAD cannot have a body',undefined);
  let uploadLimit;
  const sendingBody=bounded&&(supplied||(original!==undefined&&original.body!==null))&&(s.scheme==='http'||s.scheme==='https'||hostTransport.extraScheme(s.scheme))&&(s.signal===undefined||!abortOp(2,s.signal,undefined));
  if(sendingBody){
   const buffered=supplied?streamState(o.body)===undefined:original.body.stream===undefined;
   if(buffered)uploadLimit=op(79,undefined,undefined);
  }
  if(o.snapshotLimit!==undefined&&(uploadLimit===undefined||o.snapshotLimit<uploadLimit))uploadLimit=o.snapshotLimit;
  if(supplied){
   if(bounded&&typeof o.body==='string'){
    if(uploadLimit!==undefined&&o.body.length>uploadLimit)op(47,'Upload body exceeds the buffer limit',undefined);
    o.body=bodyValue(o.body,uploadLimit);
   }
   if(sendingBody&&uploadLimit!==undefined&&op(56,o.body,undefined)){
    // This private Request dispatches synchronously after dictionary conversion.
    // The host Vec is the independent snapshot of the live BufferSource range.
    const part=op(105,o.body,uploadLimit);s.body=body(part,undefined,null);s.body.length=op(106,part,undefined);
   }else{initBody(s,o.body,uploadLimit);if(s.body.known)s.body.length=op(61,s.body.source,undefined)}
   if(s.body.stream!==undefined){if(s.keepalive)op(47,'Stream body cannot use keepalive',undefined);if(o.duplex===undefined)op(47,'Stream body requires duplex half',undefined);if(s.mode!=='same-origin'&&s.mode!=='cors')op(47,'Stream body requires cors or same-origin',undefined)}}
  else if(original!==undefined&&original.body!==null){if(!original.body.known&&s.mode!=='cors'&&s.mode!=='same-origin')op(47,'Stream body requires cors or same-origin',undefined);if(unusable(original.body))op(47,'Input Request body is disturbed or locked',undefined);s.body=original.body;if(s.body.stream===undefined){s.body=body(original.body.source,undefined,original.body.type);s.body.length=original.body.length;original.body.used=true;original.body.source=undefined}else if(bounded){s.body=body(undefined,original.body.stream,original.body.type);s.body.length=original.body.length;s.body.known=original.body.known}else{const Transform=op(34,0,undefined),transform=new Transform(),ts=streamStateOp(transform,undefined);const proxy=invokeStream(9,original.body.stream,{readable:ts.readable,writable:ts.writable});s.body=body(undefined,proxy,original.body.type);s.body.known=original.body.known;s.body.length=original.body.length}}
  else s.body=null;
  if(uploadLimit!==undefined&&s.body.length>uploadLimit)op(47,'Upload body exceeds the buffer limit',undefined);
  op(70,this,s);
 }
 clone(){const s=state(this,0);const r=copyRequest(s);r.priority=s.priority;r.headers=op(28,s.headers,s.mode==='no-cors'?3:2);r.body=copyBody(s.body);r.signal=op(17,s.signal,undefined);const result=create(Request.prototype);op(70,result,r);return result}
}
function responseRecord(){return {__proto__:responseStateProto,kind:1,type:'default',url:'',redirected:false,status:200,statusText:'',hdrs:undefined,singleK:undefined,singleV:undefined,defaultCt:undefined,body:null}}
function applyResponseInit(s,init){
 if(init===undefined||init===null){if(browserRules)s.hdrs=op(0,undefined,4);return}
 if(!browserRules&&typeof init==='object'){
  const is=op(70,init,undefined);
  if(is!==undefined&&is.kind===1&&is.status>=200&&is.status<=599&&getPrototype(init)===ResponseProto&&
     !call1(hasOwn,init,'headers')&&!call1(hasOwn,init,'status')&&!call1(hasOwn,init,'statusText')){
   s.status=is.status;
   s.statusText=is.statusText;
   if(is.hdrs===undefined){
    s.singleK=is.singleK;s.singleV=is.singleV;s.defaultCt=is.defaultCt;
   }else{
    s.hdrs=op(28,is.hdrs,4);
   }
   return;
  }
 }
 const d=(typeof init==='object'||typeof init==='function')?init:op(44,init,undefined);
 if(d===undefined){if(browserRules)s.hdrs=op(0,undefined,4);return}
 const headers=d['headers'];
 let rawHdrs,copiedHdrs;
 if(headers!==undefined){
  if(!browserRules&&isNativeHeaders(headers)){
   copiedHdrs=op(28,headers,4);
  }else if(!browserRules&&typeof headers==='object'&&headers!==null&&getPrototype(headers)===ObjectProto&&
           ObjectProto[iteratorSymbol]===undefined&&!call1(hasOwn,headers,iteratorSymbol)){
   let rawK,count=0;
   for(const k in headers){
    count++;
    if(count===1)rawK=k;
    else break;
   }
   if(count===1){
    const v=headers[rawK];
    const vs=typeof v==='string'?v:op(18,v,undefined);
    const lk=(rawK==='Content-Type'||rawK==='content-type')?'content-type':fastHeaderName(rawK);
    if(lk===undefined)op(47,'Invalid header name',undefined);
    const cv=fastHeaderValue(vs);
    if(cv===undefined)op(47,'Invalid header value',undefined);
    s.singleK=lk;s.singleV=cv;
   }else if(count>1){
    rawHdrs=op(36,headers,undefined);
   }
  }else{
   rawHdrs=op(36,headers,undefined);
  }
 }
 const status=d['status'];
 if(status!==undefined){
  if(typeof status==='number'&&status>=0&&status<=65535&&(status|0)===status){
   if(status<200||status>599)throw new RangeErrorCtor('Invalid response status');
   s.status=status;
  }else{
   s.status=op(22,status,undefined);
  }
 }
 const text=d['statusText'];
 if(text!==undefined){
  if(text===''||text==='OK'){
   s.statusText=text;
  }else{
   const st=op(18,text,undefined);
   op(38,st,undefined);
   s.statusText=st;
  }
 }
 if(copiedHdrs!==undefined)s.hdrs=copiedHdrs;
 else if(rawHdrs!==undefined)s.hdrs=op(35,rawHdrs,4);
 else if(browserRules)s.hdrs=op(0,undefined,4);
}
function nullStatus(n){return n===101||n===103||n===204||n===205||n===304}
class Response {
 constructor(value=undefined,init=undefined){
  let limit,ss;
  if(value!==null&&value!==undefined){
   if(typeof value!=='string'){
    ss=streamState(value);
    if(ss===undefined){
     if(hostTransport!==undefined){const n=op(95,undefined,undefined);if(n>=0)limit=n}
     value=bodyValue(value,limit);
    }
   }else if(hostTransport!==undefined){
    const n=op(95,undefined,undefined);if(n>=0)limit=n;
    value=bodyValue(value,limit);
   }
  }
  const s=responseRecord();
  applyResponseInit(s,init);
  if(value!==null&&value!==undefined){
   if(nullStatus(s.status))op(47,'Status cannot have a body',undefined);
   if(ss!==undefined){
    if(ss.disturbed||ss.reader!==undefined)op(47,'Body stream is disturbed or locked',undefined);
    s.body=body(undefined,value,null);
   }else{
    initBody(s,value,limit);
   }
  }
  op(70,this,s);
 }
 clone(){
  const s=state(this,1),r=responseRecord();
  r.type=s.type;r.url=s.url;r.redirected=s.redirected;r.status=s.status;r.statusText=s.statusText;
  if(s.hdrs===undefined){
   r.singleK=s.singleK;r.singleV=s.singleV;r.defaultCt=s.defaultCt;
  }else{
   r.hdrs=op(28,s.hdrs,op(32,s.hdrs,undefined));
  }
  r.body=copyBody(s.body);
  const result=create(ResponseProto);op(70,result,r);return result;
 }
 get ok(){const s=state(this,1);return s.status>=200&&s.status<=299}
 static error(){const s=responseRecord();s.type='error';s.status=0;s.hdrs=op(0,undefined,1);const result=create(ResponseProto);op(70,result,s);return result}
 static redirect(url,status=302){const input=op(5,url,undefined),n=op(31,status,undefined),u=op(hostTransport===undefined?20:88,input,undefined)[0];if(n!==301&&n!==302&&n!==303&&n!==307&&n!==308)throw new RangeErrorCtor('Invalid redirect status');const s=responseRecord();s.status=n;const h=op(0,undefined,0);op(3,h,['location',u]);op(1,h,1);s.hdrs=h;const result=create(ResponseProto);op(70,result,s);return result}
 static json(data,init=undefined){
  if(arguments.length===0)op(47,'JSON data is required',undefined);
  const s=responseRecord();
  applyResponseInit(s,init);
  const text=call1(stringify,undefined,data);
  if(text===undefined)op(47,'Data is not JSON serializable',undefined);
  if(nullStatus(s.status))op(47,'Status cannot have a body',undefined);
  s.body=body(text,undefined,'application/json');
  if(s.hdrs===undefined){
   if(s.singleK!=='content-type')s.defaultCt='application/json';
  }else if(op(2,s.hdrs,'content-type')===null){
   op(3,s.hdrs,['content-type','application/json']);
  }
  const result=create(ResponseProto);op(70,result,s);return result;
 }
}
ResponseProto=Response.prototype;
installBody(Request.prototype);installBody(ResponseProto);
function getters(proto,kind,names){for(let i=0;i<names.length;i++){const name=names[i],getter=function(){return state(this,kind)[name]};op(40,getter,undefined);define(getter,'name',{value:'get '+name,configurable:true});define(proto,name,{get:getter,enumerable:true,configurable:true})}}
getters(Request.prototype,0,['method','url','headers','signal','destination','referrer','referrerPolicy','mode','credentials','cache','redirect','integrity','keepalive','duplex','isReloadNavigation','isHistoryNavigation']);
getters(ResponseProto,1,['type','url','redirected','status','statusText']);
(function(){
 const getter=function(){return ensureResponseHeaders(state(this,1))};
 op(40,getter,undefined);
 define(getter,'name',{value:'get headers',configurable:true});
 define(ResponseProto,'headers',{get:getter,enumerable:true,configurable:true});
})();
function finishClass(C,name){define(C.prototype,tag,{value:name,configurable:true});for(let part=0;part<2;part++){const target=part===0?C:C.prototype;const names=ownNames(target);for(let i=0;i<names.length;i++){const key=names[i];if(key==='constructor'||key==='name'||key==='length'||key==='prototype')continue;const d=getDescriptor(target,key);d.enumerable=true;define(target,key,d)}}}
finishClass(Request,'Request');finishClass(Response,'Response');
let inflightKeepaliveBytes=0;
function watchFetch(target,cell){if(cell.finished)return;const id=op(71,target,cell);if(hostTransport!==undefined&&cell.hostState!==undefined)op(86,cell.hostState,id);cell.owners++;if(cell.watch1===undefined)cell.watch1=id;else cell.watch2=id}
function fetchReleased(cell){return function(){collectFetch(cell)}}
function watchFetchStream(stream,cell){watchFetch(stream,cell);if(!cell.finished)streamState(stream).c.fetchRelease=fetchReleased(cell)}
function abandonFetch(cell){if(cell.finished)return;cell.owners--;collectFetch(cell)}
function collectFetch(cell){if(cell.finished||cell.owners!==0)return;if(cell.controller!==undefined&&streamStateOp(cell.controller,undefined).stream.reader!==undefined)return;if(hostTransport!==undefined)hostTransport.stop(cell,3);if(cell.upstream!==undefined&&!streamState(cell.upstream).reader)ignore(invokeStream(8,cell.upstream,undefined));if(cell.reader!==undefined)ignore(invokeStream(4,cell.reader,undefined));finishFetch(cell)}
function finishFetch(cell){
 if(cell.finished)return;cell.finished=true;
 if(hostTransport!==undefined)hostTransport.stop(cell,2);
 if(cell.watch1!==undefined){op(72,cell.watch1,undefined);cell.watch1=undefined}if(cell.watch2!==undefined){op(72,cell.watch2,undefined);cell.watch2=undefined}cell.owners=0;
 if(cell.token!==undefined){abortOp(5,cell.token,undefined);cell.token=undefined}
 if(cell.keepaliveBytes){if(hostTransport===undefined)inflightKeepaliveBytes-=cell.keepaliveBytes;cell.keepaliveBytes=0}
 if(cell.reader!==undefined){try{invokeStream(3,cell.reader,undefined)}catch(e){}cell.reader=undefined}
 if(cell.body!==undefined){cell.body.source=undefined;if(!cell.aborted||cell.body.used)cell.body.fetchCell=undefined}
 cell.body=undefined;cell.upstream=undefined;cell.controller=undefined;cell.signal=undefined;cell.promise=undefined;cell.blob=undefined;cell.request=undefined;cell.upload=null;
}
function ignoreFailure(){}
function ignore(p){if(p!==undefined)react(p,undefined,ignoreFailure)}
function fetchAbortCallback(cell){return function(){abortFetch(cell)}}
function abortFetch(cell){
 if(cell.finished)return;if(hostTransport!==undefined)hostTransport.stop(cell,1);cell.aborted=true;cell.error=abortOp(3,cell.signal,undefined);
 const error=cell.error,p=cell.promise;
 if(p!==undefined){cell.promise=undefined;rejectPromise(p,error)}
 if(cell.controller!==undefined){try{invokeStream(12,cell.controller,error)}catch(e){}}
 if(cell.reader!==undefined)ignore(invokeStream(4,cell.reader,error));
 else if(cell.upstream!==undefined&&!streamState(cell.upstream).reader)ignore(invokeStream(8,cell.upstream,error));
 if(cell.upload!==null)ignore(op(74,cell.upload,error));
 if(cell.blob!==undefined)op(68,cell.blob,undefined);
 cell.upload=null;finishFetch(cell);
}
function fetchStream(cell){
 const C=op(34,7,undefined);
 const source={type:'bytes',start(controller){
   if(cell.aborted){invokeStream(12,controller,cell.error);return}cell.controller=controller;
  },pull(controller){
   if(cell.aborted){invokeStream(12,controller,cell.error);return}
   if(hostTransport!==undefined&&cell.streaming)return hostTransport.pull(cell,controller);
   let reading;try{if(cell.reader===undefined){if(cell.upstream===undefined)cell.upstream=op(12,cell.blob,undefined);cell.reader=invokeStream(0,cell.upstream,undefined)}reading=op(52,cell.reader,undefined)}catch(error){finishFetch(cell);throw error}
   return chain(reading,function(record){
    if(cell.aborted)return;
    try{if(record.done){invokeStream(10,controller,undefined);finishFetch(cell);return}
     op(53,record.value,undefined);invokeStream(11,controller,record.value);
    }catch(error){finishFetch(cell);throw error}
   },function(error){if(!cell.aborted){invokeStream(12,controller,error);finishFetch(cell)}});
  },cancel(reason){
   let p;try{p=cell.reader===undefined?cell.upstream===undefined?resolved(undefined):invokeStream(8,cell.upstream,reason):invokeStream(4,cell.reader,reason)}catch(e){p=rejected(e)}
   finishFetch(cell);return p;
  }};
 setPrototype(source,null);return new C(source);
}
function fetchResponse(record,request,cell,local){
 record=op(44,record,undefined);if(record===undefined)op(47,'Fetch handler must return a response record',undefined);
 const status=record.status;
 if(typeof status!=='number'||status<200||status>999||status%1!==0)op(47,'Invalid fetch response status',undefined);
 const text=op(18,record.statusText===undefined?'':record.statusText,undefined);op(38,text,undefined);
 const s=responseRecord();s.type='basic';s.status=status;s.statusText=text;s.url=op(63,record.url===undefined?request.urlRecord:op(20,op(5,record.url,undefined),undefined)[4],undefined);s.redirected=!!record.redirected;
 s.headers=op(58,record.headers,undefined);
 let value=record.body;
 if(value!==null&&value!==undefined&&streamState(value)===undefined&&!op(56,value,undefined))op(47,'Fetch response body must be bytes, a ReadableStream, or null',undefined);
 const redirect=status===301||status===302||status===303||status===307||status===308;
 if(!local&&redirect&&request.redirect==='error')op(47,'Redirect mode is error',undefined);
 if(browserRules&&!local&&redirect&&request.redirect==='manual'){
  s.type='opaqueredirect';s.status=0;s.statusText='';s.headers=op(0,undefined,1);s.body=null;
  if(streamState(value)!==undefined)ignore(invokeStream(8,value,undefined));finishFetch(cell);
 }else if(request.method==='HEAD'||nullStatus(status)){
  s.body=null;if(streamState(value)!==undefined)ignore(invokeStream(8,value,undefined));finishFetch(cell);
 }else if(value===null||value===undefined){s.body=null;finishFetch(cell)}
 else{
  const stream=streamState(value);
  if(stream!==undefined){if(stream.disturbed||stream.reader!==undefined)op(47,'Fetch response stream is unusable',undefined);s.body=body(undefined,undefined,null);cell.upstream=value}
  else{s.body=body(op(7,value,undefined),undefined,null);cell.blob=s.body.source}
  s.body.fetchCell=cell;cell.body=s.body;
 }
 const response=create(ResponseProto);op(70,response,s);watchFetch(response,cell);return response;
}
function networkError(cell,error){if(cell.aborted)return;if(cell.upload!==null)ignore(op(74,cell.upload,error));if(cell.promise!==undefined){const p=cell.promise;cell.promise=undefined;rejectPromise(p,new TypeErrorCtor(error===undefined?'Fetch network error':error))}finishFetch(cell)}
function attachFetchResult(promise,cell){
 react(promise,function(value){
  cell.upload=null;if(cell.keepaliveBytes){if(hostTransport===undefined)inflightKeepaliveBytes-=cell.keepaliveBytes;cell.keepaliveBytes=0}if(cell.aborted)return;
  const request=cell.request;cell.request=undefined;const p=cell.promise;
  try{const response=fetchResponse(value,request,cell,false);if(!cell.aborted){cell.promise=undefined;resolvePromise(p,response)}}
  catch(e){if(!cell.aborted){cell.promise=undefined;rejectPromise(p,e instanceof TypeErrorCtor?e:new TypeErrorCtor('Invalid fetch response'));finishFetch(cell)}}
 },function(){networkError(cell)});
}
function fetch(input,init=undefined){
 let request,s;
 try{if(arguments.length===0)op(47,'Fetch input is required',undefined);request=hostTransport===undefined?new Request(input,init):new Request(input,init,ignoreFailure);s=state(request,0)}catch(e){return rejected(e)}
 const result=newPromise();
 const cell={signal:s.signal,promise:result,token:undefined,finished:false,aborted:false,error:undefined,keepaliveBytes:0,owners:0,watch1:undefined,watch2:undefined,body:undefined,reader:undefined,upstream:undefined,controller:undefined,upload:null,blob:undefined,request:undefined};
 if(hostTransport!==undefined)setPrototype(cell,null);
 cell.upload=s.body===null||s.body.stream===undefined?null:s.body.stream;
 if(s.signal!==undefined&&abortOp(2,s.signal,undefined)){const error=abortOp(3,s.signal,undefined);if(cell.upload!==null)ignore(op(74,cell.upload,error));rejectPromise(result,error);return result}
 if(s.signal!==undefined)cell.token=abortOp(4,s.signal,fetchAbortCallback(cell));

 try{
  if(hostTransport!==undefined&&(s.scheme==='data'||s.scheme==='blob')&&!op(78,s.url,undefined))op(47,'Local fetch refused',undefined);
  if(s.scheme==='data'){
   const data=op(54,s.urlRecord,undefined);const bytes=data[0];
   if(s.integrity!==''){if(s.method==='HEAD')op(47,'Integrity requires a response body',undefined);op(67,s.integrity,bytes)}
   // Local records use owned immutable storage; do not copy it into a hook record.
   const response=responseRecord();response.type='basic';response.url=op(63,s.urlRecord,undefined);response.statusText='OK';response.headers=op(0,undefined,0);op(60,response.headers,['content-type',data[1]]);op(1,response.headers,1);
   if(s.method!=='HEAD'){response.body=body(bytes,undefined,null);response.body.fetchCell=cell;cell.body=response.body;cell.blob=bytes}else finishFetch(cell);
   const value=create(ResponseProto);op(70,value,response);watchFetch(value,cell);cell.promise=undefined;resolvePromise(result,value);return result;
  }
  if(s.scheme==='blob'){
   if(s.method!=='GET')op(47,'Blob URLs require GET',undefined);const data=op(55,s.url,op(2,s.headers,'range'));
   if(s.integrity!=='')op(67,s.integrity,data[0]);
   const response=responseRecord();response.type='basic';response.url=op(63,s.urlRecord,undefined);response.status=data[4];response.statusText=data[4]===206?'Partial Content':'OK';response.headers=op(0,undefined,0);
   op(60,response.headers,['content-type',data[1]]);op(60,response.headers,['content-length',data[2]]);if(data[3]!==null)op(60,response.headers,['content-range',data[3]]);op(1,response.headers,1);
   const bytes=op(69,data[0],undefined);response.body=body(bytes,undefined,null);response.body.fetchCell=cell;cell.body=response.body;cell.blob=bytes;
   const value=create(ResponseProto);op(70,value,response);watchFetch(value,cell);cell.promise=undefined;resolvePromise(result,value);return result;
  }
  if(s.scheme==='http'||s.scheme==='https'){
   if(op(62,s.urlRecord,undefined))op(47,'Fetch URL uses a blocked port',undefined);
  }else if(hostTransport===undefined||!hostTransport.extraScheme(s.scheme))op(47,'Unsupported fetch URL scheme',undefined);
  const handler=hostTransport===undefined?op(26,undefined,undefined):hostTransport;if(handler===undefined){networkError(cell,'no fetch handler is installed');return result}
  if(hostTransport===undefined){
   if(op(2,s.headers,'accept')===null)op(60,s.headers,['accept','*/*']);
   if(op(2,s.headers,'accept-language')===null)op(60,s.headers,['accept-language','*']);
   if(op(2,s.headers,'user-agent')===null)op(60,s.headers,['user-agent',op(59,undefined,undefined)]);
   if(s.body!==null&&s.body.length!==undefined&&op(2,s.headers,'content-length')===null)op(60,s.headers,['content-length',op(30,s.body.length,undefined)]);
   else if(s.body===null&&(s.method==='POST'||s.method==='PUT')&&op(2,s.headers,'content-length')===null)op(60,s.headers,['content-length','0']);
  }
  if(browserRules&&s.keepalive&&s.body!==null){if(s.body.length===undefined||inflightKeepaliveBytes+s.body.length>65536)op(47,'Keepalive body quota exceeded',undefined);cell.keepaliveBytes=s.body.length;if(hostTransport===undefined)inflightKeepaliveBytes+=s.body.length}
  if(hostTransport!==undefined){hostTransport.start(s,cell);return result}
  cell.upload=bodyStream(s.body);
  const record={method:s.method,url:op(63,s.urlRecord,undefined),headers:op(4,s.headers,undefined),body:cell.upload,signal:s.signal,redirect:s.redirect,cache:s.cache,credentials:s.credentials,mode:s.mode,referrer:s.referrer,referrerPolicy:s.referrerPolicy,integrity:s.integrity,keepalive:s.keepalive,duplex:s.duplex};
  cell.request={method:s.method,urlRecord:s.urlRecord,redirect:s.redirect};
  const promise=promiseResolve(call1(handler,undefined,record));attachFetchResult(promise,cell);
 }catch(e){if(!cell.aborted){if(cell.upload!==null)ignore(op(74,cell.upload,e));const p=cell.promise;cell.promise=undefined;if(p!==undefined)rejectPromise(p,e instanceof TypeErrorCtor?e:new TypeErrorCtor('Fetch network error'));finishFetch(cell)}}
 return result;
}

function responseHeaderList(s){
 if(s.hdrs!==undefined)return op(4,s.hdrs,undefined);
 const sk=s.singleK,dc=s.defaultCt;
 if(sk===undefined){
  return dc===undefined?EMPTY_HDRS:dc==='text/plain;charset=UTF-8'?TEXT_HDRS:dc==='application/json'?JSON_HDRS:['content-type',dc];
 }
 if(dc===undefined){
  if(sk==='content-type'){
   const sv=s.singleV;
   if(sv==='text/html; charset=UTF-8')return HTML_HDRS;
   if(sv==='application/json')return JSON_HDRS;
   if(sv==='text/plain;charset=UTF-8')return TEXT_HDRS;
  }
  return [sk,s.singleV];
 }
 return sk<'content-type'?[sk,s.singleV,'content-type',dc]:['content-type',dc,sk,s.singleV];
}
function consumeKnownText(s){
 const b=s.body;
 if(b===null)return '';
 if(b.fetchCell!==undefined)return undefined;
 if(b.stream===undefined){
  if(b.used||b.source===undefined)return undefined;
  const src=b.source;b.source=undefined;b.used=true;
  if(typeof src==='string')return src.length>0&&src.charCodeAt(0)===65279?src.slice(1):src;
  return op(6,src,0);
 }
 const ss=streamState(b.stream),text=ss.vmText!==undefined?ss.vmText:ss.lazyText;
 if(text===undefined||ss.disturbed||ss.reader!==undefined||ss.status!=='readable')return undefined;
 retireLazyStream(ss);
 return text.length>0&&text.charCodeAt(0)===65279?text.slice(1):text;
}

// The VM HTTP bridge's egress (`serialize` in src/unikernel_vm.rs), not used
// by scripts' own Fetch calls. Phase 0: [status, sorted header list] of a
// Response, undefined for anything else. Phase 1: consume a body whose text is
// already known (a buffered source, or an untouched stream made from a string)
// as text() would and return that text; undefined when it must be read.
// Phase 2 (once, at `$init`): enable string-stream stashing and optional
// `[unwrapVmRequest, textual]` hooks. Phase 3: single-call fused egress into
// `[status, headerList, textOrNullOrUndefined]` (`null` = byte stream,
// `undefined` = async `res.text()` fallback).
// Keep the result local to the turn. A shared result array would keep
// the last response and every child of its rope live through minor GC.
function vmEgress(v,phase){
 if(phase===2){
  vmStash=true;
  if(typeof v==='function')vmUnwrap=v;
  else if(v!==undefined&&v!==null){vmUnwrap=v[0];vmTextual=v[1]}
  return undefined;
 }
 const s=op(70,v,undefined);
 if(s===undefined||s.kind!==1)return undefined;
 if(phase===3){
  const status=s.status,list=responseHeaderList(s);
  if(status===204||status===304)return [status,list,''];
  let ct=null;
  const hlen=list.length;
  if(hlen===2){if(list[0]==='content-type')ct=list[1]}
  else if(hlen===4){if(list[0]==='content-type')ct=list[1];else if(list[2]==='content-type')ct=list[3]}
  else{for(let i=0;i<hlen;i+=2){if(list[i]==='content-type'){ct=list[i+1];break}}}
  if(ct===null||!vmTextual(ct))return [status,list,null];
  return [status,list,consumeKnownText(s)];
 }
 if(phase===0)return [s.status,responseHeaderList(s)];
 return consumeKnownText(s);
}
define(__es,'vm_egress',{value:vmEgress,writable:true,configurable:true});
op(73,abandonFetch,undefined);op(40,fetch,undefined);classes=[Request,Response,fetch,consume,bodyAccess];setPrototype(classes,null);return classes;
}
op=__es.fetch_register(initialize);
delete __es.fetch_register;
})();
