// Start a second local server on port 8081. Uploads and downloads are forwarded
// as streams; no full-body aggregation is required.
serve(function (request) {
  var headers = new Headers(request.headers);
  headers.delete('host');
  return fetch('http://127.0.0.1:8081/', {
    method: request.method,
    headers: headers,
    body: request.method === 'GET' || request.method === 'HEAD' ? null : request.body,
    signal: request.signal
  }).then(function (upstream) {
    var body = upstream.status === 204 || upstream.status === 205 || upstream.status === 304 ? null : upstream.body;
    return new Response(body, { status: upstream.status, headers: upstream.headers });
  });
});
