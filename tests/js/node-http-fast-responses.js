// Check framing, callbacks and bytes on a real loopback listener. The
// plain script runner only checks compilation. The CLI test runs the server.
const http = typeof process === 'object' && process.getBuiltinModule &&
  process.getBuiltinModule('node:http');

const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
let log = [];
let closed;
const note = (...values) => log.push(values.join(':'));

// Each route: [handler, body, one complete reply?, events]
const done = 'prefinish,finish,close';
const routes = {
  writes: [(req, res) => {
    res.write('a', () => note('a'));
    res.write(Buffer.from('b'), () => note('b'));
    res.end('c', () => note('end'));
    note(res.headersSent, res.writableEnded, res.writableFinished, res.writableLength);
  }, 'abc', false, 'true:true:false:3,a,b,prefinish,end,finish,close'],
  // The shape of a web stream piped into a response by a framework.
  async promises(req, res) {
    res.flushHeaders();
    await null;
    res.write(new TextEncoder().encode('chunk'));
    for (let i = 0; i < 20; i++) await null;
    res.end();
  },
  corked: [(req, res) => { res.cork(); res.write('1'); res.write('2'); res.end('3'); }, '123', false, done],
  empty: [(req, res) => { res.write(''); res.end('tail'); }, 'tail', false, done],
  // Changes after write() returns must not reach the client.
  mutated: [(req, res) => {
    const bytes = Buffer.from('original');
    const values = ['one'];
    res.setHeader('x-list', values);
    res.write(bytes);
    bytes.fill(33);
    values.push('two');
    res.statusCode = 500;
    res.end();
  }, 'original', false, done],
  pending: [async (req, res) => {
    res.write('first ');
    await wait(5);
    res.write('second ');
    await wait(5);
    res.end('third');
  }, 'first second third', false, done],
  large: [(req, res) => { res.write('s'); res.write(Buffer.alloc(70000, 66)); res.end('t'); },
    's' + 'B'.repeat(70000) + 't', false, done],
  customWrite: [(req, res) => {
    const write = res._write;
    res._write = function (chunk, encoding, cb) { setTimeout(() => write.call(this, chunk, encoding, cb), 1); };
    res.write('x'); res.write('y'); res.end();
  }, 'xy', false, done],
  customFinal: [(req, res) => {
    const final = res._final;
    res._final = function (cb) { setTimeout(() => final.call(this, cb), 1); };
    res.write('x'); res.write('y'); res.end();
  }, 'xy', false, done],
  headers: [(req, res) => {
    res.setHeader('X-Mixed', 'v');
    note(res.getHeader('x-mixed'), res.getHeader('X-MIXED'), res.hasHeader('X-Mixed'), res.hasHeader('other'));
    const set = res.setHeader;
    res.setHeader = function (name, value) { note(name); return set.call(this, name, value); };
    res.end(req.headers['x-in']);
  }, 'in', true, 'v:v:true:false,Date,' + done],
};
routes.promises = [routes.promises, 'chunk', false, done];
// A response cut short after a write is aborted, not completed or replaced.
const aborted = {
  destroyed(req, res) { res.write('part'); res.destroy(); },
  thrown(req, res) { res.write('part', () => { throw new Error('expected'); }); res.write('more'); res.end(); },
};

function check(name, actual, expected) {
  if (actual !== expected) throw new Error(name + ': got ' + String(actual).slice(0, 200) + ', expected ' + String(expected).slice(0, 200));
}

async function checkAll(base) {
  const run = async (label) => {
    for (const name of Object.keys(routes)) {
      const [, body, complete, events] = routes[name];
      log = [];
      const response = await fetch(base + name, { headers: { 'x-in': 'in' } });
      check(label + name + ' status', response.status, 200);
      check(label + name + ' date', response.headers.has('date'), true);
      if (name === 'mutated') check(name + ' list', response.headers.get('x-list'), 'one');
      check(label + name + ' framing', response.headers.has('content-length'), complete);
      check(label + name + ' body', await response.text(), body);
      let timer;
      try {
        await Promise.race([closed, new Promise((_, reject) => {
          timer = setTimeout(() => reject(new Error('missing close for ' + name)), 5000);
        })]);
      } finally { clearTimeout(timer); }
      check(label + name + ' events', log.join(), events);
    }
  };
  await run('');
  // Hooks that are changed and restored keep working, whichever path is used.
  Object.prototype.added = 1;
  await run('polluted ');
  delete Object.prototype.added;
  await run('restored ');
  const error = console.error;
  console.error = () => {};
  for (const name of Object.keys(aborted)) {
    let failed = false;
    try {
      const response = await fetch(base + name);
      check(name + ' status', response.status, 200);
      await response.text();
    } catch { failed = true; }
    check(name + ' aborted', failed, true);
  }
  console.error = error;
  // The server survives both.
  check('alive', await (await fetch(base + 'empty')).text(), 'tail');
}

async function main() {
  const server = http.createServer((req, res) => {
    const name = req.url.slice(1);
    const events = log;
    for (const event of ['prefinish', 'finish', 'close']) res.on(event, () => events.push(event));
    closed = new Promise(resolve => res.once('close', resolve));
    (routes[name] ? routes[name][0] : aborted[name])(req, res);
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
