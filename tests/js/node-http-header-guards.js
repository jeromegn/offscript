// Header validation and case folding must produce the same results and
// errors before, during and after a String.prototype change. Repeated
// reads of req.headers return one mutable table until it is replaced.
// The plain script runner only checks compilation.
const http = typeof process === 'object' && process.getBuiltinModule &&
  process.getBuiltinModule('node:http');

function check(label, got, want) {
  if (got !== want) throw new Error(label + ': got ' + String(got) + ', want ' + String(want));
}

const long = 'X-' + 'Long'.repeat(40);
const pairs = [
  ['content-type', 'a'], ['Content-Type', 'b'], ['X-UPPER', ''], ['x_1!#$%&\'*+.^`|~', 'tab\tok'],
  [long, 'é\xff'], ['constructor', 'own'], ['__proto__', 'own'], ['X-Number', 1], ['X-List', ['a', 'b']],
  ['X-Object', { toString: () => 'object' }],
  ['', 'v'], ['bad name', 'v'], ['naïve', 'v'], ['a:b', 'v'], [undefined, 'v'], [1, 'v'], [Object('x-boxed'), 'v'],
  ['X-Bad', 'a\r\nb'], ['X-Bad', '\u0100'], ['X-Bad', '\x7f'], ['X-Bad', undefined], ['X-Bad', ['a', '\n']],
  // The name is reported before the value.
  ['bad name', 'a\nb'],
];

function outcomes() {
  const out = [];
  for (const method of ['setHeader', 'appendHeader']) {
    for (const [name, value] of pairs) {
      const message = new http.OutgoingMessage();
      try {
        check(method + ' returns the message', message[method](name, value), message);
        out.push([method, message.getHeaderNames(), message.getRawHeaderNames(), message.hasHeader(name),
          String(message.getHeader(String(name).toUpperCase()))].join('|'));
      } catch (error) {
        out.push([method, error.name, error.code, error.message].join('|'));
      }
      message.setHeader('After', 'ok');
      check(method + ' then', message.getHeader('after'), 'ok');
    }
  }
  return out.join('\n');
}

function checkOutgoing() {
  const usual = outcomes();
  check('folded', usual.includes('setHeader|content-type|Content-Type|true|b'), true);
  check('name error', usual.split('ERR_INVALID_HTTP_TOKEN').length > 10, true);
  check('value error', usual.split('ERR_INVALID_CHAR').length > 8, true);
  String.prototype.added = 1;
  check('unrelated change', outcomes(), usual);
  delete String.prototype.added;
  check('restored', outcomes(), usual);

  // Coercing a value runs user code after the name was validated.
  const { toLowerCase } = String.prototype;
  const message = new http.OutgoingMessage();
  message.setHeader('X-Coerced', { toString() { String.prototype.other = 1; return 'v'; } });
  delete String.prototype.other;
  check('coerced', message.getHeader('x-coerced') + '', 'v');
  check('method kept', String.prototype.toLowerCase, toLowerCase);
}

function checkIncoming() {
  const message = new http.IncomingMessage(null);
  const first = message.headers;
  check('same table', message.headers, first);
  first.added = 'yes';
  check('mutable', message.headers.added, 'yes');
  const own = { own: '1' };
  message.headers = own;
  check('replaced', message.headers, own);
  const lazy = new http.IncomingMessage(null);
  lazy._addHeaderLines(['X-One', '1', 'x-one', '2', 'Host', 'a', 'host', 'b'], 8);
  check('collected', JSON.stringify(lazy.headers), '{"x-one":"1, 2","host":"a"}');
  // A replaced hook can assign another table while the first one is filled.
  const swapped = new http.IncomingMessage(null);
  const other = { other: true };
  let calls = 0;
  swapped._addHeaderLines(['a', '1', 'b', '2'], 4);
  swapped._addHeaderLine = function () { calls++; this.headers = other; };
  check('swapped', swapped.headers, other);
  check('calls', calls, 2);
  check('swapped again', swapped.headers, other);
}

if (http) {
  checkOutgoing();
  checkIncoming();
}
console.log('node:http header guards ok');
