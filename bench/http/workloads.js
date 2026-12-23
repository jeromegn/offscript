// Shared, unmodified application for the Wasm and QuickJS workload comparison.
serve(async function (request) {
  var path = new URL(request.url).pathname;
  if (request.method !== 'POST') return new Response('Method not allowed', {status:405});
  if (path === '/json') {
    var input = await request.json(), total = 0, lines = [];
    for (var i = 0; i < input.items.length; i++) {
      var item = input.items[i], amount = item.quantity * item.price;
      total += amount;
      lines.push({id:item.id,amount:amount});
    }
    return Response.json({customer:input.customer,count:lines.length,total:total,lines:lines});
  }
  if (path === '/proxy') {
    var upstream = await fetch(WORKLOAD_UPSTREAM + '/echo', {
      method:'POST', body:request.body, signal:request.signal,
      headers:{'content-type':'application/octet-stream'}
    });
    return new Response(upstream.body, {status:upstream.status,headers:{'content-type':'application/octet-stream'}});
  }
  return new Response('Not found', {status:404});
});
