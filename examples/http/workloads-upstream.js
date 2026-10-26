// Separate fixture process. It buffers the upload, then emits 64 KiB chunks;
// the application under test forwards both directions without aggregation.
Deno.serve({hostname:'127.0.0.1',port:0,onListen:function(a){console.log(JSON.stringify({address:a.hostname+':'+a.port}));}}, async function(request) {
  var bytes = new Uint8Array(await request.arrayBuffer()), at = 0;
  return new Response(new ReadableStream({pull:function(controller){
    if(at===bytes.length){controller.close();return;}
    var end=Math.min(at+65536,bytes.length);controller.enqueue(bytes.subarray(at,end));at=end;
  }}), {headers:{'content-type':'application/octet-stream'}});
});
