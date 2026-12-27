// A native step can finish res.end(string) for a complete listener reply. Run
// each handler twice: once eligible for it, once with an explicit encoding,
// which always takes the general stream path. Events, public state and private stream
// flags must agree at every point where application code can run.
// The plain script runner only checks compilation. The CLI test runs the server.
const builtin = typeof process === 'object' && process.getBuiltinModule;
const http = builtin && process.getBuiltinModule('node:http');
const stream = builtin && process.getBuiltinModule('node:stream');
const events = builtin && process.getBuiltinModule('node:events');
const hooks = builtin && process.getBuiltinModule('node:async_hooks');

let log, states, recording, closed;
const note = (...values) => { if (recording) log.push(values.join(':')); };

const show = (value) => typeof value === 'function' ? 'function' :
  value === null || typeof value !== 'object' ? String(value) :
    Array.isArray(value) ? 'array' + value.length : 'object';
function snapshot(label, res) {
  const before = recording;
  recording = false;
  const fields = [label];
  for (const object of [res, res._writableState]) {
    for (const key of Reflect.ownKeys(object)) {
      // The header text contains the current time.
      const value = object[key];
      fields.push(String(key) + '=' + (key === '_header' && value ? value.length : show(value)));
    }
  }
  for (const key of ['writable', 'writableEnded', 'writableFinished', 'writableLength', 'headersSent',
    'finished', 'destroyed', 'closed', 'errored']) fields.push(key + '=' + show(res[key]));
  recording = before;
  states.push(fields.join(' '));
}
const flags = (res) => {
  const state = res._writableState;
  const key = Object.getOwnPropertySymbols(state).find((symbol) => symbol.description === 'kState');
  return [state[key], state.length, state.pendingcb].join('/');
};
// Replaces a data property during `run`, then restores the original descriptor.
function patched(object, key, replacement, run) {
  const old = Object.getOwnPropertyDescriptor(object, key);
  Object.defineProperty(object, key, typeof replacement === 'function' ?
    { value: replacement, writable: true, enumerable: old.enumerable, configurable: true } :
    { ...replacement, enumerable: old.enumerable, configurable: true });
  try { return run(); } finally { Object.defineProperty(object, key, old); }
}

const done = 'prefinish,finish,close';
// name: [handler(res, end, req), status, body, log (undefined: compare only)]
const routes = {
  plain: [(res, end) => end('ok'), 200, 'ok', done],
  // The native step reads STATUS_CODES[200], JSON and Date for every reply.
  // Move, change and hide them, before a route below makes it start over.
  statusText: [(res, end) => {
    const { STATUS_CODES } = http, text = STATUS_CODES[200];
    STATUS_CODES[200] = 'Fine';
    try { end('ok'); } finally { STATUS_CODES[200] = text; }
    note(res.statusMessage);
  }, 200, 'ok', 'prefinish,Fine,finish,close'],
  statusTextDeleted: [(res, end) => {
    const { STATUS_CODES } = http, text = STATUS_CODES[200];
    delete STATUS_CODES[200];
    try { end('ok'); } finally { STATUS_CODES[200] = text; }
    note(res.statusMessage);
  }, 200, 'ok', 'prefinish,unknown,finish,close'],
  statusTextGetter: [(res, end) => {
    patched(http.STATUS_CODES, 200, { get() { note('read'); return 'Got'; } }, () => end('ok'));
    note(res.statusMessage);
  }, 200, 'ok', 'read,prefinish,Got,finish,close'],
  movedGlobals: [(res, end) => {
    for (const name of ['Date', 'JSON']) {
      const descriptor = Object.getOwnPropertyDescriptor(globalThis, name);
      delete globalThis[name];
      Object.defineProperty(globalThis, name, descriptor);
    }
    end('ok');
    note(res.statusMessage);
  }, 200, 'ok', 'prefinish,OK,finish,close'],
  globalGetters: [(res, end) => {
    const { Date, JSON } = globalThis;
    patched(globalThis, 'Date', { get() { note('Date'); return Date; } }, () =>
      patched(globalThis, 'JSON', { get() { note('JSON'); return JSON; } }, () => end('ok')));
  }, 200, 'ok', undefined],
  // A header table that is a dictionary, with and without its own date.
  deletedHeader: [(res, end) => {
    for (const name of ['x-a', 'x-b', 'date']) res.setHeader(name, name);
    res.removeHeader('x-a');
    res.removeHeader('date');
    end('ok');
  }, 200, 'ok', done],
  stringify: [(res, end) => {
    const stringify = JSON.stringify;
    patched(JSON, 'stringify', function (...args) {
      note('stringify');
      return stringify.apply(this, args);
    }, () => end('ok'));
  }, 200, 'ok', 'stringify,' + done],
  empty: [(res, end) => end(''), 200, '', done],
  multibyte: [(res, end) => end('\u00e9\u20ac\ud83d\ude00\ud800'), 200, '\u00e9\u20ac\ud83d\ude00\ufffd', done],
  limit: [(res, end) => end('x'.repeat(21845)), 200, 'x'.repeat(21845), done],
  // Compared with the general path: prefinish may precede or follow the count.
  counted: [(res, end) => {
    const { socket } = res, before = socket.bytesWritten;
    end('h\u00e9llo');
    note(socket.bytesWritten - before);
  }, 200, 'h\u00e9llo', undefined],
  date: [(res, end) => {
    const { Date } = globalThis;
    globalThis.Date = class extends Date { constructor(...args) { super(...args); note('Date'); } };
    try { end('ok'); } finally { globalThis.Date = Date; }
  }, 200, 'ok', 'Date,' + done],
  overLimit: [(res, end) => end('y'.repeat(21846)), 200, 'y'.repeat(21846), done],
  noContent: [(res, end) => { res.statusCode = 204; end('ignored'); }, 204, '', done],
  headers: [(res, end) => {
    res.setHeader('Content-Type', 'application/json; charset=utf-8');
    res.setHeader('x-empty', '');
    res.setHeader('X-Name', 'a: b ');
    end('{}', () => note(res.getHeaderNames(), Object.keys(res.getHeaders()).length));
  }, 200, '{}', 'prefinish,content-type,x-empty,x-name,date:4,finish,close'],
  cookies: [(res, end) => { res.setHeader('Set-Cookie', ['a=1', 'b=2']); end('c'); }, 200, 'c', done],
  numberHeader: [(res, end) => { res.setHeader('x-number', 12); end('n'); }, 200, 'n', done],
  // Integer-like names enumerate first, whatever the order of insertion.
  headerOrder: [(res, end) => { res.setHeader('x-a', '1'); res.setHeader('12', 'b'); end('o'); }, 200, 'o', done],
  ownDate: [(res, end) => { res.setHeader('date', 'then'); end('d'); }, 200, 'd', done],
  noDate: [(res, end) => { res.sendDate = false; end('d'); }, 200, 'd', done],
  removed: [(res, end) => { res.setHeader('x-a', '1'); res.setHeader('x-b', '2'); res.removeHeader('x-a'); end('r'); },
    200, 'r', done],
  notFound: [(res, end) => { res.statusCode = 404; res.statusMessage = 'Gone away'; end('n'); }, 404, 'n', done],
  // Only writeHead() validates this text. It must never become a field.
  reason: [(res, end) => { res.statusMessage = 'a\r\nx-injected: 1'; end('s'); }, 200, 's', done],
  extraFields: [(res, end) => { res.locals = {}; res.socket._isIdle = false; end('e'); }, 200, 'e', done],
  sealed: [(res, end) => { Object.preventExtensions(res); end('p'); }, 200, 'p', done],
  otherSocket: [(res, end) => { res.socket = { bytesWritten: 0 }; end('p'); }, 200, 'p', done],
  committed: [(res, end) => { res.writeHead(201, 'Made', { 'x-a': '1' }); end('b'); }, 201, 'b', done],
  stringStatus: [(res, end) => { res.statusCode = '202'; end('c'); note(typeof res.statusCode); }, 202, 'c',
    'prefinish,number,finish,close'],
  badStatus: [(res, end) => {
    for (const status of [NaN, 99, 1000, undefined]) {
      res.statusCode = status;
      try { end('no'); } catch (error) { note(error.code, res.headersSent, res.writableEnded); }
    }
    res.statusCode = 200;
    end('yes');
  }, 200, 'yes', 'ERR_HTTP_INVALID_STATUS_CODE:false:false,'.repeat(4) + done],
  // The end callback, 'finish' and close stay asynchronous and in order.
  order: [(res, end) => {
    process.nextTick(note, 'before');
    note(end('ok', () => { note('end', res.writableFinished); process.nextTick(note, 'nested'); }) === res);
    note(res.writableEnded, res.writableFinished);
    process.nextTick(note, 'after');
  }, 200, 'ok', 'prefinish,true,true:false,before,end:true,finish,after,nested,close'],
  twice: [(res, end) => {
    end('one', () => note('first'));
    end('two', () => note('second'));
  }, 200, 'one', 'prefinish,first,finish,second,close'],
  writeAfterEnd: [(res, end) => {
    res.on('error', (error) => note(error.code));
    end('ok');
    res.write('late', (error) => note('write', error.code));
  }, 200, 'ok'],
  context: [(res, end) => {
    const storage = new hooks.AsyncLocalStorage();
    storage.run('inside', () => {
      res.on('finish', () => note('finish', storage.getStore()));
      end('ok', () => note('end', storage.getStore()));
    });
  }, 200, 'ok', 'prefinish,end:inside,finish,finish:inside,close'],
  detached: [(res, end) => { res.detachSocket(res.socket); end('ok'); }, 200, 'ok', done],
  prefinishThrows: [(res, end) => {
    res.on('prefinish', () => { throw new Error('expected'); });
    res.on('error', (error) => { note(error.message); res.destroy(); });
    end('ok', (error) => note('end', error && error.message));
  }, 200, 'ok'],
  prefinishDestroys: [(res, end) => {
    res.on('prefinish', () => res.destroy());
    end('ok', () => note('end'));
  }, 200, 'ok'],

  // Replaced methods and accessors, on one response and on the prototypes.
  ownWriteHead: [(res, end) => {
    const writeHead = res.writeHead;
    res.writeHead = function (...args) { note('writeHead', args.length, ...args); return writeHead.apply(this, args); };
    end('ok');
  }, 200, 'ok', 'writeHead:1:200,' + done],
  ownImplicitHeader: [(res, end) => {
    res._implicitHeader = function () { note('implicit'); this.writeHead(203); };
    end('ok');
  }, 203, 'ok', 'implicit,' + done],
  shadowingEmit: [(res, end) => {
    const emit = events.EventEmitter.prototype.emit;
    http.OutgoingMessage.prototype.emit = function (type, ...args) {
      note('emit', String(type));
      return emit.call(this, type, ...args);
    };
    try { end('ok'); } finally { delete http.OutgoingMessage.prototype.emit; }
  }, 200, 'ok', 'emit:prefinish,' + done],
  prototypeWriteHead: [(res, end) => {
    const writeHead = http.ServerResponse.prototype.writeHead;
    patched(http.ServerResponse.prototype, 'writeHead', function (status) {
      note('writeHead', status);
      return writeHead.call(this, 201);
    }, () => end('ok'));
  }, 201, 'ok', 'writeHead:200,' + done],
  prototypeWriteHeadAccessor: [(res, end) => {
    const writeHead = http.ServerResponse.prototype.writeHead;
    patched(http.ServerResponse.prototype, 'writeHead', { get() { note('get'); return writeHead; } }, () => end('ok'));
  }, 200, 'ok', 'get,' + done],
  statusCodeAccessor: [(res, end) => {
    let status = 206;
    Object.defineProperty(res, 'statusCode', {
      get() { note('get'); return status; }, set(value) { note('set'); status = value; }, configurable: true,
    });
    end('ok');
  }, 206, 'ok', 'get,set,get,' + done],
  ownWrite: [(res, end) => {
    const write = res._write;
    res._write = function (chunk, encoding, callback) {
      note('_write', String(chunk), encoding, this.writableLength);
      write.call(this, chunk, encoding, callback);
    };
    end('ok');
  }, 200, 'ok', '_write:ok:buffer:2,' + done],
  delayedFinal: [(res, end) => {
    const final = res._final;
    res._final = function (callback) { note('_final'); setTimeout(() => final.call(this, callback), 1); };
    end('ok', () => note('end'));
  }, 200, 'ok', '_final,prefinish,end,finish,close'],
  finalAccessor: [(res, end) => {
    const final = res._final;
    Object.defineProperty(res, '_final', { get() { note('_final', flags(res)); return final; }, configurable: true });
    end('ok');
  }, 200, 'ok'],
  // The second lookup can find another method.
  finalChanges: [(res, end) => {
    const final = res._final;
    let reads = 0;
    Object.defineProperty(res, '_final', {
      get() { return ++reads === 1 ? final : (callback) => { note('other'); final.call(res, callback); }; },
      configurable: true,
    });
    end('ok');
  }, 200, 'ok', 'other,' + done],
  ownEmit: [(res, end) => {
    const emit = res.emit;
    res.emit = function (type, ...args) { note('emit', String(type)); return emit.call(this, type, ...args); };
    end('ok');
  }, 200, 'ok', 'emit:prefinish,prefinish,emit:finish,finish,emit:close,close'],
  prototypeEmit: [(res, end) => {
    const emit = events.EventEmitter.prototype.emit;
    // Without a listener as well.
    res.removeAllListeners('prefinish');
    patched(events.EventEmitter.prototype, 'emit', function (type, ...args) {
      if (this === res) note('emit', String(type), flags(res));
      return emit.call(this, type, ...args);
    }, () => end('ok'));
  }, 200, 'ok'],
  prototypeEnd: [(res, end) => {
    const original = stream.Writable.prototype.end;
    patched(stream.Writable.prototype, 'end', function (...args) {
      note('Writable.end');
      return original.apply(this, args);
    }, () => end('ok'));
  }, 200, 'ok', 'Writable.end,' + done],
  // A reply that fails is an ordinary _final error. Nothing has been sent, so
  // destroying the response makes it a 500.
  replyThrows: [(res, end) => {
    res.on('error', (error) => { note(error.message); res.destroy(); });
    patched(JSON, 'stringify', () => { note(flags(res)); throw new Error('expected'); },
      () => end('ok', (error) => note('end', error && error.message)));
  }],
  // Last, since the accessor stays on a socket that later requests also use.
  bytesWritten: [(res, end) => {
    let written = 0;
    Object.defineProperty(res.socket, 'bytesWritten', {
      get() { note('get', res.writableLength); return written; },
      set(value) { note('set', value); written = value; }, configurable: true,
    });
    end('ok');
  }, 200, 'ok', 'get:2,set:2,' + done],
};

function check(name, actual, expected) {
  if (actual !== expected) {
    throw new Error(name + ': got ' + String(actual).slice(0, 2000) + ', expected ' + String(expected).slice(0, 2000));
  }
}

async function request(base, name, general, method, plain) {
  log = [];
  states = [];
  recording = true;
  const response = await fetch(base + name + '?' + (general ? 'general' : '') + (plain ? 'plain' : ''), { method });
  const body = await response.text();
  let timer;
  try {
    await Promise.race([closed, new Promise((_, reject) => {
      timer = setTimeout(() => reject(new Error('missing close for ' + name)), 5000);
    })]);
  } finally { clearTimeout(timer); }
  recording = false;
  return { status: response.status, body, log: log.join(), states: states.join('\n'),
    headers: [...response.headers].filter(([name]) => name !== 'date').join(';'), date: response.headers.has('date') };
}

async function checkAll(base) {
  for (const name of Object.keys(routes)) {
    const [, status, body, expected] = routes[name];
    // A prefinish listener rules out the native step, so also run without one.
    for (const [method, plain] of [['GET', true], ['GET', false], ['HEAD', true]]) {
      const label = method + ' ' + name + (plain ? '' : ' with prefinish');
      const fused = await request(base, name, false, method, plain);
      const general = await request(base, name, true, method, plain);
      for (const key of Object.keys(general)) check(label + ' ' + key, fused[key], general[key]);
      if (status !== undefined) check(label + ' status', fused.status, status);
      if (method === 'GET' && body !== undefined) check(label + ' body', fused.body, body);
      // HEAD responses skip _write's accounting of the body.
      if (expected !== undefined && (method === 'GET' || name !== 'bytesWritten')) check(label + ' log', fused.log, plain ? expected.replace(/(^|,)prefinish(?=,|$)/g, '').replace(/^,/, '') : expected);
    }
  }
}

async function main() {
  const server = http.createServer((req, res) => {
    const [name, mode] = req.url.slice(1).split('?');
    for (const event of mode.endsWith('plain') ? ['finish', 'close'] : ['prefinish', 'finish', 'close']) {
      res.on(event, () => { note(event); snapshot(event, res); });
    }
    closed = new Promise((resolve) => res.once('close', resolve));
    const end = (body, callback) => {
      const result = !mode.startsWith('general') ? res.end(body, callback) : res.end(body, 'utf8', callback);
      snapshot('ended', res);
      return result;
    };
    routes[name][0](res, end, req);
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  try {
    await checkAll('http://127.0.0.1:' + server.address().port + '/');
    console.log('ok');
  } catch (error) {
    console.log(String(error));
  }
  server.close();
}

if (http) main();
else console.log('ok');
