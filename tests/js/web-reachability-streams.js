var s = new ReadableStream({start(c) {c.enqueue(7); c.close();}});
var r = s.getReader(); r.read().then(x => console.log(x.value, x.done));
