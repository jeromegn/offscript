serve(function (request) {
  var path = request.url.slice(request.url.indexOf('/', request.url.indexOf('://') + 3));
  if (path === '/' || path === '/fixed') return new Response('Hello, world!');
  if (path === '/echo') return request.bytes().then(function (bytes) { return new Response(bytes, { headers: { 'content-type': 'application/octet-stream' } }); });
  if (path === '/headers') return new Response('Hello, ' + (request.headers.get('x-name') || 'world') + '!');
  if (path === '/json') return request.json().then(function (value) { return Response.json({ name: value.name, total: value.count + 1 }); });
  if (path === '/stream') return new Response(request.body, { headers: { 'content-type': 'application/octet-stream' } });
  if (path === '/upstream') return fetch(request.headers.get('x-upstream')).then(function (response) { return new Response(response.body, { status: response.status, headers: response.headers }); });
  if (path === '/parallel') {
    var url = request.headers.get('x-upstream');
    return Promise.all([fetch(url).then(function (r) { return r.text(); }), fetch(url).then(function (r) { return r.text(); })])
      .then(function (parts) { return new Response(parts[0] + parts[1]); });
  }
  return new Response('Not found', { status: 404 });
});
