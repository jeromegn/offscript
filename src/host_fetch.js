// Compiled only into runtimes using the private Rust transport.
const hostTransport={
 start(s,cell){
  let upload;
  if(s.body!==null){
   if(s.body.length===undefined||s.body.stream!==undefined||s.body.length>op(79,undefined,undefined))
    op(47,'Upload body exceeds the buffer limit or requires streaming',undefined);
   upload=op(81,s.body.source,undefined);
  }
  const headers=op(4,s.headers,undefined);
  setPrototype(headers,null);
  const meta={url:op(63,s.urlRecord,undefined),method:s.method,headers:headers,
   redirect:s.redirect,cache:s.cache,credentials:s.credentials,mode:s.mode,referrer:s.referrer,
   referrerPolicy:s.referrerPolicy,integrity:s.integrity,keepalive:s.keepalive,duplex:s.duplex};
  setPrototype(meta,null);
  cell.request={method:s.method,urlRecord:s.urlRecord};
  const packet=op(85,[cell.token,cell.keepaliveBytes],hostReceiver(cell));
  cell.hostState=packet;
  const id=op(76,[call1(stringify,undefined,meta),upload],packet);
  if(id===0){networkError(cell);return}
  cell.hostId=id;
 },
 stop(cell,event){
  if(cell.hostState!==undefined){op(87,cell.hostState,undefined);cell.hostState=undefined}
  if(cell.reading!==undefined){fulfill(cell.reading,undefined);cell.reading=undefined}
  if(cell.hostId!==undefined){const id=cell.hostId;cell.hostId=undefined;op(77,id,event)}
 },
 pull(cell,controller){
  cell.reading=newPromise();
  const pending=streamStateOp(controller,undefined).pending;
  const view=pending.count?pending.head.value:undefined;
  const wanted=view===undefined?65536:view.length-view.filled;
  op(83,cell.hostId,wanted<65536?wanted:65536);
  return cell.reading;
 }
};
function hostReceiver(cell){
 return function(mode,metadata,bytes){
  if(cell.finished)return;
  if(mode===3||mode===4||mode===0){
   const reading=cell.reading;cell.reading=undefined;
   if(mode===0&&cell.promise!==undefined){cell.hostId=undefined;networkError(cell);return}
   if(mode===3){
    invokeStream(11,cell.controller,op(82,bytes,undefined));
   }else{
    cell.hostId=undefined;
    const unused=cell.body;
    try{
     if(mode===0){
      cell.aborted=true;cell.error=new TypeErrorCtor('Fetch network error');
      if(cell.controller!==undefined)invokeStream(12,cell.controller,cell.error);
     }else if(cell.controller!==undefined){
      // Closing an incomplete BYOB element already errors the stream and its reads.
      try{op(84,cell.controller,undefined)}catch(e){invokeStream(12,cell.controller,e)}
     }
    }finally{
     finishFetch(cell);
     // Preserve an empty, readable body when the producer ends before first use.
     if(mode===4&&unused!==undefined){unused.source='';unused.known=true;unused.length=0}
     if(reading!==undefined)fulfill(reading,undefined);
    }
    return;
   }
   if(reading!==undefined)fulfill(reading,undefined);return;
  }
  const p=cell.promise,request=cell.request;
  try{
   const h=call1(parse,undefined,metadata),s=responseRecord();
   s.type=h.type;
   s.redirected=h.redirected;
   if(s.type!=='opaque')s.url=op(63,h.url===null?request.urlRecord:op(20,h.url,undefined)[4],undefined);
   const hidden=s.type==='opaque'||s.type==='opaqueredirect';
   if(s.type==='opaque')s.redirected=false;
   s.status=hidden?0:h.status;
   s.statusText=hidden?'':op(18,h.statusText,undefined);op(38,s.statusText,undefined);
   s.headers=op(58,h.headers,undefined);
   cell.request=undefined;cell.promise=undefined;cell.upload=null;
   cell.keepaliveBytes=0;
   const stream=mode===2;
   if(!stream){cell.hostId=undefined;cell.hostState=undefined}
   if(!hidden&&request.method!=='HEAD'&&!nullStatus(s.status)&&(stream||bytes!==undefined)){
    cell.streaming=stream;
    const source=stream?undefined:op(80,bytes,undefined);
    s.body=body(source,undefined,null);cell.blob=source;s.body.fetchCell=cell;cell.body=s.body;
   }else{finishFetch(cell)}
   const result=create(Response.prototype);op(70,result,s);watchFetch(result,cell);
   resolvePromise(p,result);
  }catch(e){rejectPromise(p,new TypeErrorCtor('Invalid fetch response'));finishFetch(cell)}
 };
}
