// A native step can open a listener exchange by copying a template. Compare
// its objects with the ones the ordinary path builds, and check that every
// hook which the ordinary path runs still runs after the template was made.
// The plain script runner only checks compilation. The CLI test runs the server.
const builtin = typeof process === 'object' && process.getBuiltinModule;
const http = builtin && process.getBuiltinModule('node:http');
const stream = builtin && process.getBuiltinModule('node:stream');
const events = builtin && process.getBuiltinModule('node:events');

function check(label, got, want) {
  if (got !== want) throw new Error(label + '\n got ' + got + '\nwant ' + want);
}

// Everything reflection can see, following objects that belong to the exchange.
function describe(roots, host) {
  const seen = new Map(), lines = [];
  const known = new Map([[http.IncomingMessage.prototype, 'IncomingMessage'], [http.ServerResponse.prototype, 'ServerResponse'],
    [stream.Readable.ReadableState.prototype, 'ReadableState'], [stream.Writable.WritableState.prototype, 'WritableState'],
    [Object.prototype, 'Object'], [Array.prototype, 'Array'], [Map.prototype, 'Map'], [Function.prototype, 'Function'], [null, 'null']]);
  const name = (value) => {
    // The automatic Host header includes the listener's ephemeral port.
    if (value === host) return 'string <listener>';
    if (typeof value === 'function') return 'function ' + value.name + value.length;
    if (typeof value !== 'object' || value === null) return typeof value + ' ' + String(value);
    if (!seen.has(value)) { seen.set(value, seen.size); queue.push(value); }
    return '#' + seen.get(value);
  };
  const queue = [];
  roots.forEach(name);
  while (queue.length) {
    const object = queue.shift(), proto = Object.getPrototypeOf(object);
    const line = ['#' + seen.get(object), known.get(proto) ?? (proto === Object.getPrototypeOf(roots[0].socket) ? 'Socket' : 'other'),
      Object.isExtensible(object), JSON.stringify(Object.keys(object))];
    if (object instanceof Map) line.push('map');
    else for (const key of Reflect.ownKeys(object)) {
      const d = Object.getOwnPropertyDescriptor(object, key);
      // These differ from one request or connection to the next.
      const changes = ['remotePort', 'ticket', 'localPort', 'bytesRead', 'bytesWritten'].includes(key) ||
        String(key) === 'Symbol(kConnection)';
      line.push(String(key) + '=' + ('value' in d ? changes ? typeof d.value : name(d.value) : 'accessor') + (d.writable ? 'w' : '') + (d.enumerable ? 'e' : '') + (d.configurable ? 'c' : ''));
    }
    lines.push(line.join(' '));
  }
  return lines.join('\n');
}

// Replaces a property while `run` is pending, then restores it.
async function patched(object, key, descriptor, run) {
  const old = Object.getOwnPropertyDescriptor(object, key);
  Object.defineProperty(object, key, { configurable: true, enumerable: old ? old.enumerable : false, ...descriptor });
  try { return await run(); } finally {
    if (old) Object.defineProperty(object, key, old);
    else delete object[key];
  }
}

let seen, reads = 0;
const connected = new Set();
async function listen(ordinary) {
  let serial = 0;
  const server = http.createServer((req, res) => {
    // Both paths must observe a replacement byteLength getter.
    const count = reads;
    // A new property gives the server another layout, so no plan stays valid.
    if (ordinary) server['serial' + serial++] = true;
    seen = { req, res, count, connected: connected.has(req.socket), text: describe([req, res], server.base.slice(7)) };
    if (req.url === '/hold') return;
    if (req.method === 'POST') {
      const chunks = [];
      req.on('data', (chunk) => chunks.push(chunk));
      req.on('end', () => res.end(Buffer.concat(chunks)));
    } else res.end(JSON.stringify([req.method, req.url, req.headers['x-name'], req.httpVersion]));
  });
  server.on('connection', (socket) => { connected.add(socket); });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  server.base = 'http://127.0.0.1:' + server.address().port;
  return server;
}

async function send(server, path = '/x?y=1', options = {}) {
  const response = await fetch(server.base + path, {
    ...options, headers: { 'x-name': 'reader', ...options.headers },
  });
  return { ...seen, status: response.status, body: await response.text() };
}

async function run() {
  const native = await listen(false), ordinary = await listen(true);
  try {
    const typed = Object.getPrototypeOf(Uint8Array.prototype);
    const length = Object.getOwnPropertyDescriptor(typed, 'byteLength').get;
    const both = async (label, path, options) => {
      const a = await send(native, path, options), b = await send(ordinary, path, options);
      check(label, a.text, b.text);
      check(label + ' status', a.status, b.status);
      check(label + ' body', a.body, b.body);
      check(label + ' connection', a.connected && b.connected, true);
      return [a, b];
    };
    // The first request makes the plan.
    await send(native);
    await send(ordinary);
    await both('GET', '/x?y=1');
    await both('no query', '/');
    await both('HEAD', '/head', { method: 'HEAD' });
    await both('DELETE', '/d', { method: 'DELETE' });
    const [post] = await both('POST', '/p', { method: 'POST', body: 'h\u00e9llo' });
    check('POST text', post.body, 'h\u00e9llo');
    await both('escaped', '/%C3%A9', { headers: { 'x-name': 'a"b\\c' } });

    const [a, b] = await patched(typed, 'byteLength', { get() {
      // Dispatch and the handler run in one turn. Forget reads of earlier turns.
      if (reads++ === 0) queueMicrotask(() => { reads = 0; });
      return length.call(this);
    } }, () => both('counted', '/p', { method: 'POST', body: 'counted' }));
    check('length getter calls', [a.count, b.count].join(), '1,1');

    // Requests own their objects, their tables and their closures.
    const one = await send(native), two = await send(native);
    for (const key of ['req', 'res']) check('separate ' + key, one[key] === two[key], false);
    // The socket belongs to the connection, which fetch() can use again.
    check('socket of a connection', one.req.socket === two.req.socket, one.req.socket.remotePort === two.req.socket.remotePort);
    for (const [label, read] of [['events', (e) => e.req._events],
      ['response events', (e) => e.res._events], ['readable state', (e) => e.req._readableState], ['writable state', (e) => e.res._writableState],
      ['buffer', (e) => e.req._readableState.buffer], ['pipes', (e) => e.req._readableState.pipes], ['trailers', (e) => e.req.rawTrailers],
      ['headers', (e) => e.req.rawHeaders], ['onwrite', (e) => e.res._writableState.onwrite]]) check('separate ' + label, read(one) === read(two), false);
    one.req.rawTrailers.push('x');
    one.req._events.custom = 1;
    one.res._writableState.extra = 1;
    await both('after changes to an old request', '/x');

    // Each of these runs, or matters, while the ordinary path opens an exchange.
    const { EventEmitter } = events;
    let calls = 0;
    const counting = (original) => ({ writable: true, value: function (...args) { calls++; return Reflect.apply(original, this, args); } });
    const accessor = { get() { return undefined; }, set() { calls++; } };
    for (const [label, object, key, descriptor] of [
      ['EventEmitter.init', EventEmitter, 'init', counting(EventEmitter.init)],
      ['on', EventEmitter.prototype, 'on', counting(EventEmitter.prototype.on)],
      ['on in front', http.ServerResponse.prototype, 'on', counting(EventEmitter.prototype.on)],
      ['request setter', http.IncomingMessage.prototype, 'rawTrailers', accessor],
      ['response setter', http.ServerResponse.prototype, 'strictContentLength', accessor],
      ['stream setter', stream.Readable.prototype, 'complete', accessor],
      ['state setter', stream.Writable.WritableState.prototype, 'writelen', accessor],
      ['object setter', Object.prototype, 'httpVersion', accessor],
      ['Function.prototype.call', Function.prototype, 'call', counting(Function.prototype.call)],
      ['Object.create', Object, 'create', counting(Object.create)],
      ['emit', EventEmitter.prototype, 'emit', counting(EventEmitter.prototype.emit)],
    ]) {
      const count = async (server) => {
        // The first request to a listener makes its plan, the next one uses it.
        await send(server);
        await send(server);
        // Read the count in the handler. Later work is not part of opening.
        let opened;
        server.prependOnceListener('request', () => { opened = calls; });
        return await patched(object, key, descriptor, async () => {
          calls = 0;
          const result = await send(server);
          return { ...result, opened };
        });
      };
      // A new listener, since every change delays the next plan of an old one.
      const fresh = await listen(false);
      let first, second;
      try {
        first = await count(fresh);
        second = await count(ordinary);
      } finally { fresh.close(); }
      check(label + ' called', first.opened > 0, true);
      check(label + ' calls', first.opened, second.opened);
      check(label + ' objects', first.text, second.text);
    }
    // Binary HTTP/1.1 request packets bypass JSON.parse and TextDecoder.decode
    // on both native and ordinary paths.
    for (const [label, object, key] of [
      ['JSON.parse', JSON, 'parse'],
      ['TextDecoder.decode', TextDecoder.prototype, 'decode'],
    ]) {
      const original = object[key];
      const fresh = await listen(false);
      try {
        await send(fresh);
        await send(fresh);
        for (const [mode, server] of [['native', fresh], ['ordinary', ordinary]]) {
          let opened;
          server.prependOnceListener('request', () => { opened = calls; });
          await patched(object, key, counting(original), async () => {
            calls = 0;
            await send(server);
          });
          check(label + ' bypassed on ' + mode, opened, 0);
        }
      } finally { fresh.close(); }
    }
    // EventEmitter.init reads the capture flag from the current prototype.
    const emitterPrototype = EventEmitter.prototype, renewed = await listen(false);
    try {
      await send(renewed);
      await send(renewed);
      EventEmitter.prototype = Object.create(emitterPrototype);
      EventEmitter.captureRejections = true;
      check('replaced EventEmitter.prototype', (await send(renewed)).text, (await send(ordinary)).text);
    } finally {
      EventEmitter.prototype = emitterPrototype;
      renewed.close();
    }

    // Application code that runs between the hook check and the plan must not
    // make its own replacement the expected value.
    const init = EventEmitter.init, set = Map.prototype.set;
    for (const [label, object, key, wrap] of [
      ['byteLength', typed, 'byteLength', (change) => ({ get() { change(); return length.call(this); } })],
      ['Map.set', Map.prototype, 'set', (change) => ({ writable: true, value(k, v) { if (v && v.res) change(); return set.call(this, k, v); } })],
    ]) {
      const late = await listen(false);
      try {
        await patched(object, key, wrap(() => { EventEmitter.init = function (options) { calls++; return Reflect.apply(init, this, [options]); }; }),
          () => send(late, '/p', { method: 'POST', body: 'late' }));
        let opened;
        late.prependOnceListener('request', () => { opened = calls; });
        calls = 0;
        await send(late);
        check(label + ' replaced a hook before the plan', opened > 0, true);
      } finally {
        EventEmitter.init = init;
        late.close();
      }
    }
    EventEmitter.captureRejections = true;
    try { await both('captureRejections', '/x'); } finally { EventEmitter.captureRejections = false; }
    for (const server of [native, ordinary]) server.joinDuplicateHeaders = true;
    const [joined] = await both('joinDuplicateHeaders', '/x');
    check('joinDuplicateHeaders value', joined.req.joinDuplicateHeaders, true);
    for (const server of [native, ordinary]) server.joinDuplicateHeaders = undefined;
    await both('restored', '/x');

    // A disconnect finds the exchange that the native step registered.
    const controller = new AbortController();
    const held = fetch(native.base + '/hold', { signal: controller.signal }).catch(() => 'aborted');
    seen = null;
    while (!seen || seen.req.url !== '/hold') await new Promise((resolve) => setTimeout(resolve, 5));
    const closed = new Promise((resolve) => seen.res.once('close', resolve));
    controller.abort();
    check('abort', await held, 'aborted');
    await closed;
    check('aborted', seen.req.destroyed || seen.res.destroyed, true);
    console.log('ok');
  } catch (error) {
    console.log(String(error));
  }
  native.close();
  ordinary.close();
}

if (http) run();
else console.log('ok');
