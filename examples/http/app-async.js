// Same routes and response contents as app.js, expressed with async/await.
async function upstreamText(url) {
  var response = await fetch(url);
  return await response.text();
}

serve(async function (request) {
  var path = request.url.slice(request.url.indexOf('/', request.url.indexOf('://') + 3));
  if (path === '/' || path === '/fixed') return new Response('Hello, world!');
  if (path === '/echo') {
    var bytes = await request.bytes();
    return new Response(bytes, { headers: { 'content-type': 'application/octet-stream' } });
  }
  if (path === '/headers') return new Response('Hello, ' + (request.headers.get('x-name') || 'world') + '!');
  if (path === '/json') {
    var value = await request.json();
    return Response.json({ name: value.name, total: value.count + 1 });
  }
  if (path === '/stream') return new Response(request.body, { headers: { 'content-type': 'application/octet-stream' } });
  if (path === '/upstream') {
    var response = await fetch(request.headers.get('x-upstream'));
    return new Response(response.body, { status: response.status, headers: response.headers });
  }
  if (path === '/parallel') {
    var url = request.headers.get('x-upstream');
    var parts = await Promise.all([upstreamText(url), upstreamText(url)]);
    return new Response(parts[0] + parts[1]);
  }
  return new Response('Not found', { status: 404 });
});
