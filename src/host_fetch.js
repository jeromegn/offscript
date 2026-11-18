// Compiled only into runtimes using the private Rust transport.
const hostTransport={
 document:op(108,undefined,undefined),
 extraScheme(scheme){return this.document&&scheme!=='data'&&scheme!=='blob'&&scheme!=='about'&&scheme!=='javascript'},
 start(s,cell){
  const packet=op(85,cell.token,hostReceiver(cell));
  if(cell.keepaliveBytes)op(107,packet,cell.keepaliveBytes);
  cell.hostState=packet;
  let upload;
  if(s.body!==null){
   if(s.body.stream!==undefined){
    const id=dispatchUpload(s,cell,packet,undefined,s.body.known?103:96);
    if(id===0)return;
    op(97,packet,cell.upload);
    if(id>0){
     const options=streamState(cell.upload).c.bytes?{mode:'byob'}:undefined;
     cell.uploadReader=invokeStream(0,cell.upload,options);streamState(cell.upload).disturbed=true;
     return;
    }
    cell.bufferId=-id;
    const limit=op(79,undefined,undefined);
    if(s.body.length!==undefined&&s.body.length>limit)op(47,'Upload body exceeds the buffer limit',undefined);
    op(90,packet,limit);
    bufferUpload(s,cell,packet);
    return;
   }
   upload=op(81,s.body.source,undefined);
  }
  dispatchUpload(s,cell,packet,upload);
 },
 stop(cell,event){
  if(cell.uploadReader!==undefined){op(97,cell.hostState,undefined);cell.uploadReader=undefined}
  if(cell.bufferId!==undefined){
   op(97,cell.hostState,undefined);op(92,cell.hostState,undefined);op(77,cell.bufferId,4);cell.bufferId=undefined;
  }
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
function bufferUpload(s,cell,packet){
 const reading=op(33,s.body.stream,function(chunk){op(91,packet,chunk)});
 react(reading,function(){
  const pages=op(92,packet,undefined);
  if(pages===undefined)return;
  op(97,packet,undefined);cell.upload=null;
  const id=cell.bufferId;
  try{if(op(102,id,pages)){cell.hostId=id;cell.bufferId=undefined}else networkError(cell)}catch(e){networkError(cell)}
 },function(e){
  if(op(92,packet,undefined)!==undefined){
   const reason=new TypeErrorCtor('Upload exceeds its limit or the stream failed');
   const source=cell.upload;cell.upload=null;networkError(cell);ignore(op(74,source,reason));
  }
 });
}
function dispatchUpload(s,cell,packet,upload,operation=76){
 cell.request=op(63,s.urlRecord,undefined);cell.headMethod=s.method==='HEAD';
 const id=op(operation,[cell.request,s.method,s.mode,s.credentials,s.cache,s.redirect,
  s.referrer,s.referrerPolicy,s.integrity,s.duplex,s.headers,s.priority|s.keepalive,upload],packet);
 if(id===0){const source=cell.upload;cell.upload=null;if(source!==null)ignore(op(74,source,new TypeErrorCtor('Fetch network error')));networkError(cell)}else if(id>0)cell.hostId=id;
 return id;
}
function readUpload(cell,packet,credit){
 function failed(reason){
  if(!op(98,packet,undefined))return;
  op(97,packet,undefined);op(100,cell.hostId,-1);cell.hostId=undefined;cell.uploadReader=undefined;
  const source=cell.upload;cell.upload=null;ignore(op(74,source,reason));networkError(cell);
 }
 const reading=op(104,cell.uploadReader,credit);
 react(reading,function(record){
  if(!op(98,packet,undefined))return;
  try{
   if(record.done){
    op(97,packet,undefined);cell.upload=null;cell.uploadReader=undefined;op(100,cell.hostId,-2);
   }else if(!op(99,cell.hostId,record.value))readUpload(cell,packet,credit);
  }catch(e){failed(e)}
 },failed);
}
function hostReceiver(cell){
 return function(mode,metadata,bytes){
  if(cell.finished)return;
  if(mode>6){readUpload(cell,cell.hostState,mode-6);return}
  if(cell.uploadReader!==undefined){
   op(97,cell.hostState,undefined);cell.uploadReader=undefined;
   const source=cell.upload;cell.upload=null;
   ignore(op(74,source,mode===0?new TypeErrorCtor('Fetch network error'):op(101,undefined,undefined)));
   if(cell.finished)return;
  }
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
   const h=op(94,metadata,undefined),s=responseRecord();
   const kind=h[0];
   s.type=kind===0?'basic':kind===1?'cors':kind===2?'opaque':'opaqueredirect';
   s.redirected=h[4];
   if(kind!==2)s.url=h[3]===undefined?request:op(63,op(20,h[3],undefined)[4],undefined);
   const hidden=kind>=2;
   s.status=h[1];s.statusText=h[2];s.headers=h[5];
   cell.request=undefined;cell.promise=undefined;cell.upload=null;
   cell.keepaliveBytes=0;
   const stream=mode===2;
   if(!stream){cell.hostId=undefined;cell.hostState=undefined}
   if(!hidden&&!cell.headMethod&&!nullStatus(s.status)&&(stream||bytes!==undefined)){
    cell.streaming=stream;
    const source=stream?undefined:op(80,bytes,undefined);
    s.body=body(source,undefined,null);
    if(stream||cell.signal!==undefined){cell.blob=source;s.body.fetchCell=cell;cell.body=s.body}
   }else{finishFetch(cell)}
   const result=create(Response.prototype);op(70,result,s);if(stream||cell.signal!==undefined)watchFetch(result,cell);
   resolvePromise(p,result);
  }catch(e){rejectPromise(p,new TypeErrorCtor('Invalid fetch response'));finishFetch(cell)}
 };
}
