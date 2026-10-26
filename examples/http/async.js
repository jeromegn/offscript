// Run with: ferroscript-http --listen 127.0.0.1:8080 examples/http/async.js
// POST JSON such as {"name":"reader","count":41}.
serve(async function (request) {
  if (request.method !== 'POST') return new Response('Send a JSON POST request.');
  try {
    const value = await request.json();
    return Response.json({ name: value.name, total: value.count + 1 });
  } catch (error) {
    return Response.json({ error: 'Could not process the JSON request' }, { status: 400 });
  }
});
