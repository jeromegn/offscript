// Original in-process echo: both engines run their actual fetch implementation.
const count = 64;
const payload='x'.repeat(1048576),embedded=typeof JAWSM!=='undefined';
const dispatcher={dispatch(opts,h){let aborted=false,resume;h.onConnect(reason=>{aborted=true;h.onError(reason)});h.onHeaders(200,['content-type','text/plain'],()=>{if(resume){const f=resume;resume=undefined;f()}},'OK');(async()=>{if(opts.body)for await(const chunk of opts.body){if(aborted)return;if(h.onData(Buffer.from(chunk.buffer,chunk.byteOffset,chunk.byteLength))===false)await new Promise(f=>resume=f)}if(!aborted)h.onComplete([])})().catch(e=>h.onError(e));return true}};
if(embedded)JAWSM.setFetchHandler(async req=>({status:200,statusText:'OK',headers:['content-type','text/plain'],body:req.body,url:req.url,redirected:false}));
(async function(){const start=Date.now();let sum=0;for(let i=0;i<count;i++){const r=await fetch('https://example.test/echo',{method:'POST',body:payload,...(embedded?{}:{dispatcher})});sum+=(await r.text()).length;}console.log(sum,Date.now()-start)})();
