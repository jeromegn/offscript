// Produce a response incrementally. The host asks for the next chunk only when
// its HTTP writer is ready; all application work stays inside Wasm.
serve(function () {
  var next = 0, encoder = new TextEncoder();
  return new Response(new ReadableStream({
    pull: function (controller) {
      if (next === 100) { controller.close(); return; }
      controller.enqueue(encoder.encode('chunk ' + next++ + '\n'));
    },
    cancel: function () { console.log('Response reader cancelled'); }
  }), { headers: { 'content-type': 'text/plain;charset=UTF-8' } });
});
