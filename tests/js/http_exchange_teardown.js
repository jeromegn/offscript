// Once an async handler's reply is complete, node:http destroys the request
// and the response without the callbacks of a general stream teardown. Run
// each handler twice: as is, and with own destroy() methods that call the
// original ones and so take the general path. Events, their order, public
// state and private stream flags must agree. The plain script runner only
// checks compilation. The CLI test runs the server.
const builtin = typeof process === 'object' && process.getBuiltinModule;
const http = builtin && process.getBuiltinModule('node:http');
const hooks = builtin && process.getBuiltinModule('node:async_hooks');

function check(label, got, want) {
  if (got !== want) throw new Error(label + ': got ' + String(got) + ', want ' + String(want));
}
const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

function flags(state) {
  // Node.js has no such state on a response.
  if (state === undefined) return '';
  const key = Object.getOwnPropertySymbols(state).find((symbol) => symbol.description === 'kState');
  return [state[key], state.length, state.pendingcb].join('/');
}
function snapshot({ req, res }) {
  return [res.destroyed, res.closed, res.writableFinished, res.errored, res.socket === null, flags(res._writableState),
    req.destroyed, req.closed, req.aborted, req.complete, req.errored, flags(req._readableState)].join();
}

// name: [handler(exchange, end), events, request options]
const usual = 'finish,res close,req close';
const routes = {
  json: [({ req, res }, end) => {
    const name = new URL(req.url, 'http://localhost').searchParams.get('name');
    res.setHeader('content-type', 'application/json');
    end(JSON.stringify({ name, host: typeof req.headers.host }));
  }, usual],
  // Reads neither the headers nor the body, and adds no other listener.
  bytes: [({ res }) => res.end(Buffer.from('bytes')), usual],
  streamed: [async ({ res }) => { res.write('a'); await wait(1); res.end('b'); }, usual],
  noBody: [({ res }) => { res.statusCode = 204; res.end(); }, usual],
  unread: [(exchange, end) => end('u'), usual, { method: 'POST', body: 'x'.repeat(1000) }],
  consumed: [async ({ req }, end) => {
    let size = 0;
    for await (const chunk of req) size += chunk.length;
    end(String(size));
  }, undefined, { method: 'POST', body: 'x'.repeat(1000) }],
  endCallback: [({ note }, end) => end('c', () => note('end')), 'end,' + usual],
  // Listeners can be added until the very tick that emits the event.
  late: [({ req, res, note }, end) => {
    res.once('finish', () => process.nextTick(() => {
      note(res.destroyed, req.destroyed, res.closed, req.closed);
      res.on('close', () => note('late res'));
      req.on('close', () => note('late req'));
    }));
    end('l');
  }, 'finish,true:true:true:true,res close,late res,req close,late req'],
  // Each 'close' has its own tick, before any that its listeners queue.
  ticks: [({ res, note }, end) => {
    res.on('close', () => process.nextTick(note, 'tick'));
    end('t');
  }, usual + ',tick'],
  context: [({ req, res, note }, end) => {
    const storage = new hooks.AsyncLocalStorage();
    res.on('close', () => note('res', storage.getStore()));
    req.on('close', () => note('req', storage.getStore()));
    storage.run('inside', () => end('c'));
  }, 'finish,res close,res:inside,req close,req:inside'],
  ownEmit: [({ req, res, note }, end) => {
    for (const [name, message] of [['res', res], ['req', req]]) {
      const emit = message.emit;
      message.emit = function (type, ...args) { note(name + '.emit', type); return emit.call(this, type, ...args); };
      // Without any listener as well.
      if (name === 'req') message.removeAllListeners('close');
    }
    end('e');
  }],
  // A replaced _destroy() is called once and may finish later.
  ownDestroy: [({ req, res, note }, end) => {
    for (const [name, message] of [['res', res], ['req', req]]) {
      const destroy = message._destroy;
      message._destroy = function (error, callback) {
        note(name + '._destroy', String(error), this.destroyed, this.closed);
        process.nextTick(() => destroy.call(this, error, callback));
      };
    }
    end('d');
  }, 'finish,res._destroy:null:true:false,req._destroy:null:true:false,res close,req close'],
  destroyAccessor: [({ res, note }, end) => {
    const destroy = res._destroy;
    Object.defineProperty(res, '_destroy', { configurable: true, get() { note('get'); return destroy; } });
    end('a');
  }, 'finish,get,res close,req close'],
  otherDestroyAccessor: [({ res, note }, end) => {
    const destroy = res._destroy;
    Object.defineProperty(res, '_destroy', {
      configurable: true, get() { note('get'); return (...args) => destroy.apply(res, args); },
    });
    end('a');
  }, 'finish,get,res close,req close'],
  destroyGetterFails: [({ res, note }, end) => {
    res.on('error', (error) => note(error.message));
    Object.defineProperty(res, '_destroy', { get() { note('get'); throw new Error('expected'); } });
    end('f');
  }, 'finish,get,expected,res close,req close'],
  destroyFails: [({ res, note }, end) => {
    res.on('error', (error) => note(error.message));
    res._destroy = () => { throw new Error('expected'); };
    end('f');
  }, 'finish,expected,res close,req close'],
  destroyedByListener: [({ req, res }, end) => {
    res.on('finish', () => { res.destroy(); req.destroy(); });
    end('x');
  }],
  otherRequest: [({ req, res }, end) => {
    res.on('close', () => req.destroy());
    res.req = undefined;
    end('r');
  }, usual],
};

let current;
async function exchange(base, name, general) {
  const log = [];
  const note = (...values) => { log.push(values.join(':')); };
  const [handler, , options] = routes[name];
  let seen;
  current = async (req, res) => {
    seen = { req, res, note };
    if (general) {
      for (const message of [req, res]) {
        const { destroy } = message;
        message.destroy = function (...args) { return destroy.apply(this, args); };
      }
    }
    res.on('finish', () => note('finish'));
    res.on('close', () => note('res close'));
    req.on('close', () => note('req close'));
    await Promise.resolve();
    await handler(seen, (body, callback) => res.end(body, callback));
  };
  const response = await fetch(base + name + '?name=World', options);
  const body = await response.text();
  for (let i = 0; i < 500 && !(seen.res.closed && seen.req.closed); i++) await wait(2);
  await wait(2);
  return { status: response.status, body, type: response.headers.get('content-type'), log: log.join(),
    state: snapshot(seen) };
}

async function checkExchanges() {
  let failure;
  const server = http.createServer((req, res) => {
    // Graceful shutdown helpers mark the shared socket and listen like this.
    req.socket._isIdle = false;
    res.on('finish', () => { req.socket._isIdle = true; });
  });
  server.on('request', (req, res) => {
    current(req, res).catch((error) => { failure ??= error; res.destroy(); });
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const base = 'http://127.0.0.1:' + server.address().port + '/';
  try {
    for (const name of Object.keys(routes)) {
      const fast = await exchange(base, name, false);
      const general = await exchange(base, name, true);
      if (failure) throw failure;
      for (const key of Object.keys(general)) check(name + ' ' + key, fast[key], general[key]);
      if (routes[name][1] !== undefined) check(name + ' log', fast.log, routes[name][1]);
    }
    const { body, type } = await exchange(base, 'json', false);
    check('body', body, '{"name":"World","host":"string"}');
    check('type', type, 'application/json');
  } finally { server.close(); }
}

function checkHeaders() {
  const lines = ['Host', 'a', 'host', 'b', 'X-List', '1', 'x-list', '2', 'Cookie', 'c=1', 'cookie', 'd=2',
    'Set-Cookie', 'e=1', 'set-cookie', 'f=2', '12', 'n'];
  const read = (change) => {
    const message = new http.IncomingMessage(null);
    if (change) change(message);
    message._addHeaderLines(lines.slice(), lines.length);
    return JSON.stringify(message.headers);
  };
  check('duplicates', read(),
    '{"12":"n","host":"a","x-list":"1, 2","cookie":"c=1; d=2","set-cookie":["e=1","f=2"]}');
  check('joined', read((message) => { message.joinDuplicateHeaders = true; }),
    '{"12":"n","host":"a, b","x-list":"1, 2","cookie":"c=1; d=2","set-cookie":["e=1","f=2"]}');
  check('one cookie', (() => {
    const message = new http.IncomingMessage(null);
    message._addHeaderLines(['Set-Cookie', 'e=1'], 2);
    return JSON.stringify(message.headers);
  })(), '{"set-cookie":["e=1"]}');
  let calls = 0;
  check('own method', read((message) => {
    const add = message._addHeaderLine;
    message._addHeaderLine = function (...args) { calls++; add.apply(this, args); };
  }), read());
  check('own method calls', calls, lines.length / 2);

  let reads = 0;
  read((message) => {
    Object.defineProperty(message, 'joinDuplicateHeaders', { get() { reads++; return false; } });
  });
  check('join setting read per field', reads, lines.length / 2);

  // Header validation, before, during and after an application replaces the
  // string methods it uses. Node.js calls charCodeAt and toLowerCase as well.
  const response = new http.ServerResponse({ method: 'GET' });
  const code = (name, value) => {
    try { response.setHeader(name, value); return 'ok'; } catch (error) { return error.code; }
  };
  const validate = () => {
    check('validation', [code('X-Name', 'v'), code('x-number', 1), code('bad name', 'v'), code('', 'v'),
      code('x', 'a\nb'), code('x', ['a', 'b\n']), code('x', undefined)].join(), 'ok,ok,ERR_INVALID_HTTP_TOKEN,' +
      'ERR_INVALID_HTTP_TOKEN,ERR_INVALID_CHAR,ERR_INVALID_CHAR,ERR_HTTP_INVALID_HEADER_VALUE');
    check('stored', JSON.stringify([response.getHeader('x-name'), response.getRawHeaderNames()]),
      '["v",["X-Name","x-number"]]');
  };
  validate();
  const { charCodeAt, toLowerCase } = String.prototype;
  let replaced;
  String.prototype.charCodeAt = () => 0;
  try { replaced = code('x-name', 'v'); } finally { String.prototype.charCodeAt = charCodeAt; }
  check('replaced charCodeAt', replaced, 'ERR_INVALID_HTTP_TOKEN');
  validate();
  const folded = [];
  String.prototype.toLowerCase = function () { folded.push(String(this)); return toLowerCase.call(this); };
  try { code('X-Folded', 'v'); } finally { String.prototype.toLowerCase = toLowerCase; }
  check('replaced toLowerCase', folded.includes('X-Folded'), true);
  response.removeHeader('x-folded');
  validate();
}

async function main() {
  try {
    checkHeaders();
    await checkExchanges();
    console.log('ok');
  } catch (error) {
    console.log(String(error));
  }
}

if (http) main();
else console.log('ok');
