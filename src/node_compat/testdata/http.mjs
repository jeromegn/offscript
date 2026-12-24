import http, {
  METHODS, STATUS_CODES, validateHeaderName, validateHeaderValue, Agent, globalAgent,
  IncomingMessage, ServerResponse, OutgoingMessage, ClientRequest, Server, maxHeaderSize,
} from 'node:http';
import h2 from 'http';
import https from 'node:https';
import { Readable } from 'node:stream';
const p = (...a) => console.log(a.map(x => typeof x === 'string' ? x : JSON.stringify(x)).join(' '));
const err = (f) => { try { f(); return 'no throw'; } catch (e) { return [e.name, e.code, e.message]; } };

p('identity', http === h2, http.METHODS === METHODS, http.globalAgent === globalAgent, http.Agent === Agent,
  typeof http.request, typeof http.get, typeof http.createServer, maxHeaderSize, http.maxHeaderSize);
p('methods', METHODS.length, METHODS);
p('status codes', Object.keys(STATUS_CODES).length, STATUS_CODES);

// Header validation.
for (const name of ['content-type', 'X-Custom_1', "!#$%&'*+-.^_`|~", '', 'bad name', 'a:b', 'ü', 'tab\t']) {
  p('validateHeaderName', JSON.stringify(name), err(() => validateHeaderName(name)));
}
p('validateHeaderName label', err(() => validateHeaderName('x y', 'Trailer name')));
for (const value of ['text/plain', 'tab\tok', 'latin1 é', 'line\nbreak', 'nul\0', 42, ['a', 'b']]) {
  p('validateHeaderValue', JSON.stringify(value), err(() => validateHeaderValue('x-test', value)));
}
p('validateHeaderValue undefined', err(() => validateHeaderValue('x-test', undefined)));
p('validateHeaderName number', err(() => validateHeaderName(5)));
{
  const valid = [];
  for (const c of [0, 8, 9, 10, 13, 31, 32, 33, 126, 127, 128, 255, 256, 0xd800]) {
    const value = 'prefix' + String.fromCharCode(c) + 'suffix';
    if (err(() => validateHeaderValue('x-test', value)) === 'no throw') valid.push(c);
  }
  p('header value boundaries', valid);
  const out = new OutgoingMessage();
  const name = 'prefix-X-aZ.09-suffix'.slice(7, -7);
  out.setHeader(name, '  spaced\t').appendHeader('x-Az.09', 'two');
  p('normalized names', out.getHeaderNames(), out.getRawHeaderNames(), out.getHeader('X-AZ.09'));
}

// Agents.
{
  const a = new Agent();
  p('agent defaults', a.defaultPort, a.protocol, a.keepAlive, a.keepAliveMsecs, a.maxSockets, a.maxFreeSockets,
    a.maxTotalSockets, a.scheduling, a.totalSocketCount, Object.keys(a.requests), Object.keys(a.sockets), Object.keys(a.freeSockets));
  const b = new Agent({ keepAlive: true, maxSockets: 4, timeout: 1000, scheduling: 'fifo' });
  p('agent options', b.keepAlive, b.maxSockets, b.options.timeout, b.scheduling, b.options.path, b instanceof (await import('node:events')).EventEmitter);
  p('getName', a.getName(), a.getName({ host: 'example.com', port: 8080, localAddress: '10.0.0.1' }), a.getName({ host: 'h', family: 6 }));
  p('globalAgent', globalAgent instanceof Agent, globalAgent.defaultPort, globalAgent.protocol, globalAgent.keepAlive,
    globalAgent.options.keepAlive, globalAgent.scheduling, globalAgent.options.timeout);
  p('agent errors', err(() => new Agent({ scheduling: 'random' })), err(() => new Agent({ maxSockets: 0 })));
  a.destroy();
}
{
  const a = new https.Agent();
  p('https agent', a instanceof Agent, a.defaultPort, a.protocol, a.maxCachedSessions);
  p('https getName', a.getName({ host: 'secure.test', port: 443, servername: 'other.test', rejectUnauthorized: false }));
  p('https globalAgent', https.globalAgent instanceof https.Agent, https.globalAgent.defaultPort, https.globalAgent.protocol,
    https.globalAgent.keepAlive, https.globalAgent !== globalAgent);
  p('https exports', Object.keys(https).filter((k) => ['Agent', 'Server', 'createServer', 'get', 'request', 'globalAgent'].includes(k)).sort());
}

// IncomingMessage.
{
  const m = new IncomingMessage(null);
  p('incoming', m instanceof Readable, m.httpVersion, m.method, m.url, m.statusCode, m.statusMessage, m.complete, m.aborted,
    m.headers, m.rawHeaders, m.trailers, m.rawTrailers, m.headersDistinct, m.trailersDistinct);
  m.headers = { 'x-set': '1' };
  p('incoming headers setter', m.headers);
}

// ServerResponse header bookkeeping (no socket).
{
  const req = new IncomingMessage(null);
  req.method = 'GET';
  const res = new ServerResponse(req);
  p('response', res instanceof OutgoingMessage, res.statusCode, res.statusMessage, res.headersSent,
    res.sendDate, res.finished, res.writableEnded, res.req === req, res.chunkedEncoding);
  p('setHeader chain', res.setHeader('Content-Type', 'text/plain') === res);
  res.setHeader('X-Multi', ['a', 'b']);
  res.setHeader('x-num', 7);
  res.appendHeader('X-Multi', 'c');
  res.appendHeader('Set-Cookie', 'a=1');
  res.appendHeader('set-cookie', ['b=2', 'c=3']);
  p('getHeader', res.getHeader('content-type'), res.getHeader('X-MULTI'), res.getHeader('x-num'), res.getHeader('missing'));
  p('getHeaderNames', res.getHeaderNames(), res.getRawHeaderNames());
  const headers = res.getHeaders();
  p('getHeaders', Object.getPrototypeOf(headers), headers);
  p('hasHeader', res.hasHeader('Content-Type'), res.hasHeader('nope'));
  res.removeHeader('x-num');
  p('removeHeader', res.hasHeader('x-num'), res.getHeaderNames().length);
  p('setHeader errors', err(() => res.setHeader('bad header', 'v')), err(() => res.setHeader('x-a', undefined)),
    err(() => res.setHeader('x-a', 'v\r\n')), err(() => res.getHeader(1)), err(() => res.removeHeader(2)));
  p('writeHead status', err(() => res.writeHead(99)), err(() => res.writeHead(1000)));
  res.statusCode = 404;
  p('statusCode', res.statusCode, STATUS_CODES[res.statusCode]);
}
{
  const out = new OutgoingMessage();
  out.setHeaders(new Headers({ 'x-one': '1', 'x-two': '2' }));
  out.setHeaders(new Map([['x-three', '3']]));
  p('setHeaders', out.getHeaders());
  p('setHeaders error', err(() => out.setHeaders('nope')));
}

// Client and server construction without I/O.
{
  const server = http.createServer();
  p('server', server instanceof Server, server.listening, typeof server.listen, typeof server.close, server.timeout,
    server.keepAliveTimeout, server.headersTimeout, server.requestTimeout, server.maxHeadersCount, server.maxRequestsPerSocket);
  p('https server', https.createServer() instanceof https.Server, https.createServer() instanceof Server);
  p('ClientRequest', typeof ClientRequest, ClientRequest.prototype instanceof OutgoingMessage);
  p('bad method', err(() => http.request({ method: 'BAD METHOD', host: 'x.test' })));
  p('bad protocol', err(() => http.request({ protocol: 'ftp:', host: 'x.test' })));
  p('https on http', err(() => http.request('https://x.test/')));
  p('bad path', err(() => http.request({ host: 'x.test', path: '/a b' })));
}
p('done');
