// Same unmodified JavaScript runs in Ferroscript, QuickJS and the Deno oracle.
// The embedding supplies a trusted upstream base as configuration.
var gatewayBase = new URL(GATEWAY_UPSTREAM);

function gatewayDelay(ms, signal) {
  return new Promise(function (resolve, reject) {
    signal.throwIfAborted();
    var timer = setTimeout(function () { signal.removeEventListener('abort', abort); resolve(); }, ms);
    function abort() { clearTimeout(timer); signal.removeEventListener('abort', abort); reject(signal.reason); }
    signal.addEventListener('abort', abort, {once:true});
  });
}
async function gatewayFetch(url, signal) {
  var response = await fetch(url.href, {signal:signal});
  if (response.status === 503) {
    await response.text(); // Release the first response before retrying.
    await gatewayDelay(2, signal);
    url.searchParams.set('attempt', '2');
    response = await fetch(url.href, {signal:signal});
  }
  if (!response.ok) { await response.text(); throw new Error('Upstream failed'); }
  return await response.json();
}
serve(async function (request) {
  var url = new URL(request.url);
  if (url.pathname === '/health') return Response.json({ok:true});
  if (url.pathname !== '/aggregate') return new Response('Not found', {status:404});
  if (request.method !== 'GET') return new Response('Method not allowed', {status:405});
  var controller = new AbortController();
  var timeout = url.searchParams.get('timeout') === 'short' ? 10 : 2000;
  var timer = setTimeout(function () { controller.abort(new DOMException('Deadline exceeded','TimeoutError')); }, timeout);
  var signal = AbortSignal.any([request.signal, controller.signal]);
  try {
    var left = new URL('left', gatewayBase), right = new URL('right', gatewayBase);
    var query = url.searchParams.get('q') || '', delay = url.searchParams.get('delay') || '0';
    left.searchParams.set('q', query); right.searchParams.set('q', query);
    left.searchParams.set('delay', delay); right.searchParams.set('delay', delay);
    if (url.searchParams.has('retry')) right.searchParams.set('retry','1');
    if (url.searchParams.has('fail')) right.searchParams.set('fail','1');
    var replies = await Promise.all([gatewayFetch(left, signal), gatewayFetch(right, signal)]);
    var items = new Map(), tags = new Set();
    for (var i=0;i<replies.length;i++) {
      var rows=replies[i].items;
      for (var j=0;j<rows.length;j++) {
        var row=rows[j];items.set(row.id,row);
        for(var k=0;k<row.tags.length;k++)tags.add(row.tags[k]);
      }
    }
    return Response.json({query:query,count:items.size,items:Array.from(items.values()),tags:Array.from(tags)});
  } catch(error) {
    return Response.json({error:error && error.name === 'TimeoutError' ? 'timeout' : 'upstream'}, {status:error && error.name === 'TimeoutError' ? 504 : 502});
  } finally {
    clearTimeout(timer);
    controller.abort(); // Detach composition listeners and cancel unfinished I/O.
  }
});
