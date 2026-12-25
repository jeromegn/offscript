// All requests of one TCP connection share a socket, which outlives their
// responses. fetch() decides which connection to use, so identify each one by
// the client's port. The plain script runner only checks compilation. The CLI
// test runs the server, and another one sends its own bytes.
const http = typeof process === 'object' && process.getBuiltinModule &&
  process.getBuiltinModule('node:http');

function check(label, got, want) {
  if (got !== want) throw new Error(label + ': got ' + String(got) + ', want ' + String(want));
}
const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

async function run() {
  const opened = [], active = new Set(), messages = new Set();
  let failure, requests = 0, last;
  const server = http.createServer((req, res) => {
    const { socket } = req;
    try {
      requests++;
      const known = opened.filter((entry) => entry.port === socket.remotePort);
      check('connection events for a port', known.length, 1);
      check('socket', known[0].socket, socket);
      check('response socket', res.socket, socket);
      check('open', socket.destroyed || !socket.writable || !socket.readable, false);
      check('requests at a time', active.has(socket), false);
      check('new messages', messages.has(req) || messages.has(res), false);
      check('timeout of an earlier request', socket.timeout, 0);
      check('listeners of an earlier request', socket.listenerCount('timeout'), 0);
    } catch (error) { failure ??= error; }
    active.add(socket);
    messages.add(req).add(res);
    res.on('finish', () => {
      try { check('detached after finish', res.socket, null); }
      catch (error) { failure ??= error; }
    });
    res.on('close', () => {
      active.delete(socket);
      if (res.writableFinished && !socket.destroyed) {
        const before = socket.timeout;
        res.setTimeout(1234);
        try { check('late timeout', socket.timeout, before); }
        catch (error) { failure ??= error; }
      }
    });
    last = socket;
    res.setTimeout(60000, () => {});
    if (req.url === '/destroy') { res.destroy(); return; }
    if (req.url === '/status') { res.statusCode = 204; res.end(); return; }
    if (req.url === '/bytes') { res.end(Buffer.from('ok')); return; }
    if (req.url === '/stream') { res.write('o'); setTimeout(() => res.end('k'), 1); return; }
    if (req.method === 'POST') { req.resume(); req.on('end', () => res.end('ok')); return; }
    res.end('ok');
  });
  server.on('connection', (socket) => {
    const entry = { socket, port: socket.remotePort, closes: 0 };
    opened.push(entry);
    socket.on('close', () => { entry.closes++; });
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const base = 'http://127.0.0.1:' + server.address().port;
  const closes = (socket) => opened.find((entry) => entry.socket === socket).closes;
  async function get(path, options) {
    const response = await fetch(base + path, options);
    const text = await response.text();
    if (failure) throw failure;
    return text;
  }
  try {
    for (let i = 0; i < 4; i++) {
      check('string', await get('/string'), 'ok');
      check('bytes', await get('/bytes'), 'ok');
      check('stream', await get('/stream'), 'ok');
      check('status', await get('/status'), '');
      check('HEAD', await get('/string', { method: 'HEAD' }), '');
      check('POST', await get('/post', { method: 'POST', body: 'x'.repeat(100000) }), 'ok');
    }
    check('reused a connection', opened.length < requests, true);
    await Promise.all(Array.from({ length: 8 }, (_, i) => get(i % 2 ? '/stream' : '/string')));

    // An interrupted response takes its connection with it.
    await get('/destroy').catch(() => '');
    if (failure) throw failure;
    check('destroyed with its response', last.destroyed, true);
    check('after a destroyed response', await get('/string'), 'ok');

    // So does an application that destroys an idle socket.
    const idle = last;
    check('idle', idle.destroyed || active.has(idle), false);
    idle.destroy();
    idle.destroy();
    await wait(20);
    check('close of an idle socket', closes(idle), 1);
    check('after an idle socket', await get('/string'), 'ok');
    check('new socket', last === idle, false);

    // close() ends the idle connections. Each socket hears of it once.
    server.close();
    for (let i = 0; i < 500 && opened.some((entry) => entry.closes === 0); i++) await wait(10);
    check('closes', opened.every((entry) => entry.closes === 1 && entry.socket.destroyed), true);
    console.log('ok');
  } catch (error) {
    console.log(String(error));
    server.close();
  }
}

if (http) run();
else console.log('ok');
