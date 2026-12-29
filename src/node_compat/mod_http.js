// node:http — an HTTP client over the runtime's fetch(), and request/response
// objects for embedder-driven servers (Server#handleFetch).
//
// Client: ClientRequest collects the request body and sends it with
// globalThis.fetch(url, { redirect: 'manual' }), so 3xx responses reach the
// caller as in Node.js. A body written before end() is sent as one byte array
// (no copy for a single chunk); after flushHeaders() the body streams through
// a ReadableStream (duplex: 'half') with write-callback backpressure. The
// response body is pulled from Response.body on demand by IncomingMessage.
// There is no real socket: req.socket is a small metadata object that owns the
// idle timer ('timeout') and forwards destroy() to its request.
//
// Server: CLI listeners use demand-driven reads and acknowledged writes over
// the host's HTTP transport. Socketless embedders pass Web Requests to
// server.handleFetch(request), which resolves to a Web Response. Both paths
// expose Node streams to the request handler.
//
// Header name/value validation follows Node.js lib/_http_common.js (MIT
// License, Copyright Joyent, Inc. and other Node contributors). Use the same
// Wasm token validator as Fetch and retain JS coercion and error handling.
import { EventEmitter } from 'node:events';
import { Buffer } from 'node:buffer';
import { Readable, Writable, Duplex } from 'node:stream';
import { URL, urlToHttpOptions } from 'node:url';
import process from 'node:process';

const nextTick = process.nextTick;
const originalStreams = __es.node_core.streams;
const {
  httpIncoming, httpOutgoing, kFastByteWrite, writableEnd, canEndInOnePacket,
  finishHttpPacket, finishHttpGeneral,
  writableDestroy, readableDestroy, destroyHttpWritable, destroyHttpReadable, destroyHttpPair,
  emitHttpPairCloseNT,
  kWritableState, W_HTTP_INITIAL, W_HTTP_FAST_MASK, W_HTTP_DESTROY_MASK, kHttpConstructed, W_HTTP_SYNC,
  W_HTTP_FINISHED, W_ON_FINISHED, W_DEFAULT_UTF8_ENCODING,
  S_DESTROYED_CONSTRUCTED, S_DESTROYED_CLOSED,
} = originalStreams;
const coreEvents = __es.node_core.eventsInternals;
const guard = __es.node_guard;
const intact = __es.node_intact;
const matches = __es.node_matches;
const stringHooks = coreEvents.stringHooks;
const kCapture = coreEvents.kCapture;
const eventEmit = EventEmitter.prototype.emit;
const call0 = __es.call0;
const call1 = __es.call1;
const call2 = __es.call2;
const call3 = __es.call3;
const nativeIsUint8Array = typeof __es.node_is_uint8_array === 'function' ? __es.node_is_uint8_array : null;
const nativeUtf8ByteLength = typeof __es.node_utf8_byte_length === 'function' ? __es.node_utf8_byte_length : null;
const nativeBufUtf8Write = typeof __es.node_buf_utf8_write === 'function' ? __es.node_buf_utf8_write : null;
const nativeBufView = typeof __es.node_buf_view === 'function' ? __es.node_buf_view : null;
const armHttpTurnFlush = __es.node_http_date;
const ArrayIsArray = Array.isArray;
const ObjectKeys = Object.keys;
const ObjectAssign = Object.assign;
const NumberIsInteger = Number.isInteger;
const ReflectApply = Reflect.apply;
const U8 = Uint8Array;
const TypedArrayProto = Object.getPrototypeOf(U8.prototype);
const originalMapSet = Map.prototype.set;
const originalMapDelete = Map.prototype.delete;
const timerSet = globalThis.setTimeout;
const timerClear = globalThis.clearTimeout;
const microtaskQueue = typeof globalThis.queueMicrotask === 'function' ? globalThis.queueMicrotask : null;
function noop() {}

function bufSliceView(buf, len) {
  if (nativeBufView !== null) {
    const v = nativeBufView(buf, 0, len);
    if (v !== undefined) return v;
  }
  return new U8(buf.buffer, buf.byteOffset, len);
}

// ---------------------------------------------------------------------------
// Errors.
function makeNodeError(Base, code, message) {
  const error = new Base(message);
  Object.defineProperty(error, 'toString', {
    value: function toString() { return this.name + ' [' + code + ']: ' + this.message; },
    enumerable: false, writable: true, configurable: true,
  });
  error.code = code;
  return error;
}
function describe(value) {
  if (value == null) return ' Received ' + value;
  if (typeof value === 'function') return ' Received function ' + (value.name || '<anonymous>');
  if (typeof value === 'object') {
    const ctor = value.constructor;
    return ctor && ctor.name ? ' Received an instance of ' + ctor.name : ' Received ' + typeof value;
  }
  let shown = String(value);
  if (shown.length > 28) shown = shown.slice(0, 25) + '...';
  if (typeof value === 'string') shown = "'" + shown + "'";
  return ' Received type ' + typeof value + ' (' + shown + ')';
}
function ERR_INVALID_ARG_TYPE(name, expected, actual) {
  return makeNodeError(TypeError, 'ERR_INVALID_ARG_TYPE',
    'The "' + name + '" ' + (name.indexOf('.') === -1 ? 'argument' : 'property') + ' must be ' + expected + '.' + describe(actual));
}
function ERR_INVALID_HTTP_TOKEN(what, value) {
  return makeNodeError(TypeError, 'ERR_INVALID_HTTP_TOKEN', what + ' must be a valid HTTP token ["' + value + '"]');
}
function ERR_HTTP_INVALID_HEADER_VALUE(value, name) {
  return makeNodeError(TypeError, 'ERR_HTTP_INVALID_HEADER_VALUE', 'Invalid value "' + value + '" for header "' + name + '"');
}
function ERR_INVALID_CHAR(what, field) {
  return makeNodeError(TypeError, 'ERR_INVALID_CHAR', 'Invalid character in ' + what + (field === undefined ? '' : ' ["' + field + '"]'));
}
function ERR_HTTP_HEADERS_SENT(action) {
  return makeNodeError(Error, 'ERR_HTTP_HEADERS_SENT', 'Cannot ' + action + ' headers after they are sent to the client');
}
function ERR_OUT_OF_RANGE(name, range, value) {
  return makeNodeError(RangeError, 'ERR_OUT_OF_RANGE',
    'The value of "' + name + '" is out of range. It must be ' + range + '. Received ' + String(value));
}
function connResetException(message) {
  return makeNodeError(Error, 'ECONNRESET', message);
}
function makeAbortError(cause) {
  const error = makeNodeError(Error, 'ABORT_ERR', 'The operation was aborted');
  error.name = 'AbortError';
  if (cause !== undefined) error.cause = cause;
  return error;
}

// ---------------------------------------------------------------------------
// Constants.
export const METHODS = [
  'ACL', 'BIND', 'CHECKOUT', 'CONNECT', 'COPY', 'DELETE', 'GET', 'HEAD', 'LINK', 'LOCK',
  'M-SEARCH', 'MERGE', 'MKACTIVITY', 'MKCALENDAR', 'MKCOL', 'MOVE', 'NOTIFY', 'OPTIONS',
  'PATCH', 'POST', 'PROPFIND', 'PROPPATCH', 'PURGE', 'PUT', 'QUERY', 'REBIND', 'REPORT',
  'SEARCH', 'SOURCE', 'SUBSCRIBE', 'TRACE', 'UNBIND', 'UNLINK', 'UNLOCK', 'UNSUBSCRIBE',
];

export const STATUS_CODES = {
  100: 'Continue', 101: 'Switching Protocols', 102: 'Processing', 103: 'Early Hints',
  200: 'OK', 201: 'Created', 202: 'Accepted', 203: 'Non-Authoritative Information',
  204: 'No Content', 205: 'Reset Content', 206: 'Partial Content', 207: 'Multi-Status',
  208: 'Already Reported', 226: 'IM Used',
  300: 'Multiple Choices', 301: 'Moved Permanently', 302: 'Found', 303: 'See Other',
  304: 'Not Modified', 305: 'Use Proxy', 307: 'Temporary Redirect', 308: 'Permanent Redirect',
  400: 'Bad Request', 401: 'Unauthorized', 402: 'Payment Required', 403: 'Forbidden',
  404: 'Not Found', 405: 'Method Not Allowed', 406: 'Not Acceptable',
  407: 'Proxy Authentication Required', 408: 'Request Timeout', 409: 'Conflict', 410: 'Gone',
  411: 'Length Required', 412: 'Precondition Failed', 413: 'Payload Too Large',
  414: 'URI Too Long', 415: 'Unsupported Media Type', 416: 'Range Not Satisfiable',
  417: 'Expectation Failed', 418: "I'm a Teapot", 421: 'Misdirected Request',
  422: 'Unprocessable Entity', 423: 'Locked', 424: 'Failed Dependency', 425: 'Too Early',
  426: 'Upgrade Required', 428: 'Precondition Required', 429: 'Too Many Requests',
  431: 'Request Header Fields Too Large', 451: 'Unavailable For Legal Reasons',
  500: 'Internal Server Error', 501: 'Not Implemented', 502: 'Bad Gateway',
  503: 'Service Unavailable', 504: 'Gateway Timeout', 505: 'HTTP Version Not Supported',
  506: 'Variant Also Negotiates', 507: 'Insufficient Storage', 508: 'Loop Detected',
  509: 'Bandwidth Limit Exceeded', 510: 'Not Extended', 511: 'Network Authentication Required',
};

export const maxHeaderSize = 16384;

// ---------------------------------------------------------------------------
// Validation (RFC 9110 token and field-value).
// tchar = "!" / "#" / "$" / "%" / "&" / "'" / "*" / "+" / "-" / "." / "^" / "_"
//       / "`" / "|" / "~" / DIGIT / ALPHA
const headerName = __es.node_header_name;
const invalidHeaderChar = __es.node_invalid_header_char;
const stringPrototype = String.prototype;
const charCodeAt = stringPrototype.charCodeAt;
const toLowerCase = stringPrototype.toLowerCase;
const lookupGetter = Object.prototype.__lookupGetter__;
const tokenTable = new U8(128);
for (let c = 48; c <= 57; c++) tokenTable[c] = 1;
for (let c = 65; c <= 90; c++) tokenTable[c] = 1;
for (let c = 97; c <= 122; c++) tokenTable[c] = 1;
{
  const extra = "!#$%&'*+-.^_`|~";
  for (let i = 0; i < extra.length; i++) tokenTable[extra.charCodeAt(i)] = 1;
}

function checkIsHttpToken(value) {
  const n = value.length;
  if (n === 0) return false;
  for (let i = 0; i < n; i++) {
    const c = value.charCodeAt(i);
    if (c >= 128 || tokenTable[c] === 0) return false;
  }
  return true;
}

// Whether the String methods used below are still the original ones. Checking
// the pinned String.prototype token first costs two epoch XORs; fall back to
// single-property node_matches if an unrelated property was added to String.prototype.
function nativeHeaderChars() {
  return (intact && intact(stringHooks.token)) ||
    (matches && matches(stringPrototype, 'charCodeAt', charCodeAt)) ||
    (!lookupGetter.call(stringPrototype, 'charCodeAt') && stringPrototype.charCodeAt === charCodeAt);
}
function nativeHeaderFolding() {
  return (intact && intact(stringHooks.token)) ||
    (matches && matches(stringPrototype, 'toLowerCase', toLowerCase)) ||
    (!lookupGetter.call(stringPrototype, 'toLowerCase') && stringPrototype.toLowerCase === toLowerCase);
}

// True when `value` has a character outside HTAB / SP..~ / obs-text (0x80-0xff).
function checkInvalidHeaderChar(value) {
  const s = typeof value === 'string' ? value : String(value);
  if (invalidHeaderChar && typeof s === 'string' && nativeHeaderChars()) {
    return invalidHeaderChar(s);
  }
  for (let i = 0, n = s.length; i < n; i++) {
    const c = s.charCodeAt(i);
    if (c < 32 ? c !== 9 : c === 127 || c > 255) return true;
  }
  return false;
}

function validateHeaderName(name, label) {
  if (typeof name === 'string' && name.length !== 0) {
    if (headerName && nativeHeaderChars()) {
      const key = headerName(name);
      if (key !== undefined) return key;
    } else if (checkIsHttpToken(name)) {
      return undefined;
    }
  }
  throw ERR_INVALID_HTTP_TOKEN(label || 'Header name', name);
}

// With two primitive strings no user code runs between validation and folding.
// A value coercion can change the string methods, so fold after it as usual.
function validateOutgoingHeader(name, value) {
  const nativeChars = nativeHeaderChars();
  let key;
  if (typeof name === 'string' && name.length !== 0) {
    if (headerName && nativeChars) {
      key = headerName(name);
      if (key === undefined) throw ERR_INVALID_HTTP_TOKEN('Header name', name);
    } else if (!checkIsHttpToken(name)) {
      throw ERR_INVALID_HTTP_TOKEN('Header name', name);
    }
  } else {
    throw ERR_INVALID_HTTP_TOKEN('Header name', name);
  }
  if (key !== undefined && invalidHeaderChar && typeof value === 'string') {
    if (invalidHeaderChar(value)) throw ERR_INVALID_CHAR('header content', name);
  } else {
    validateHeaderValue(name, value);
    if (key === undefined || !nativeHeaderChars()) return undefined;
  }
  return key === name || nativeHeaderFolding() ? key : undefined;
}

function validateHeaderValue(name, value) {
  if (value === undefined) throw ERR_HTTP_INVALID_HEADER_VALUE(value, name);
  if (ArrayIsArray(value)) {
    for (let i = 0; i < value.length; i++) {
      if (checkInvalidHeaderChar(value[i])) throw ERR_INVALID_CHAR('header content', name);
    }
  } else if (checkInvalidHeaderChar(value)) {
    throw ERR_INVALID_CHAR('header content', name);
  }
}

// Wrappers with Node's exported arities.
function exportedValidateHeaderName(name, label) { validateHeaderName(name, label); }
function exportedValidateHeaderValue(name, value) { validateHeaderValue(name, value); }
export { exportedValidateHeaderName as validateHeaderName, exportedValidateHeaderValue as validateHeaderValue };

// "/^[!-ÿ]*$/" for request paths.
function hasUnescapedPathChar(path) {
  for (let i = 0, n = path.length; i < n; i++) {
    const c = path.charCodeAt(i);
    if (c < 0x21 || c > 0xff) return true;
  }
  return false;
}

function asciiLower(s) {
  for (let i = 0, n = s.length; i < n; i++) {
    const c = s.charCodeAt(i);
    if (c >= 65 && c <= 90) return s.toLowerCase();
  }
  return s;
}

// Header lookup accepts arbitrary strings, including non-token names.
// Always index by the folded name and only perform a single property read.
function headerKey(name) {
  const folded = headerName ? headerName(name) : undefined;
  return folded === undefined ? asciiLower(name) : folded;
}

function startsWithAsciiCI(s, prefix) {
  if (s.length < prefix.length) return false;
  for (let i = 0; i < prefix.length; i++) {
    let c = s.charCodeAt(i);
    if (c >= 65 && c <= 90) c += 32;
    if (c !== prefix.charCodeAt(i)) return false;
  }
  return true;
}

function getTimerDuration(msecs, name) {
  if (typeof msecs !== 'number') throw ERR_INVALID_ARG_TYPE(name, 'of type number', msecs);
  if (!(msecs >= 0)) throw ERR_OUT_OF_RANGE(name, '>= 0', msecs);
  return msecs;
}

function validateHost(host, name) {
  if (host !== null && host !== undefined && typeof host !== 'string') {
    throw ERR_INVALID_ARG_TYPE('options.' + name, 'of type string or one of undefined or null', host);
  }
  return host;
}

function isURL(value) {
  return value != null && typeof value === 'object' && typeof value.href === 'string' &&
    !!value.protocol && value.auth === undefined && value.path === undefined;
}

// Hop-by-hop and framing headers the fetch transport owns.
function isTransportRequestHeader(lower) {
  switch (lower) {
    case 'host': case 'connection': case 'content-length': case 'transfer-encoding':
    case 'keep-alive': case 'upgrade': case 'expect': case 'proxy-connection': case 'te':
    case 'trailer':
      return true;
  }
  return false;
}
function isTransportResponseHeader(lower) {
  return lower === 'transfer-encoding' || lower === 'connection' || lower === 'keep-alive';
}

// Bytes of a chunk handed to _write (strings when the stream keeps them).
function toBytes(chunk, encoding) {
  if (typeof chunk === 'string') return Buffer.from(chunk, encoding === 'buffer' ? undefined : encoding);
  if (nativeIsUint8Array !== null ? nativeIsUint8Array(chunk) : chunk instanceof U8) return chunk;
  if (ArrayBuffer.isView(chunk)) return new U8(chunk.buffer, chunk.byteOffset, chunk.byteLength);
  return Buffer.from(chunk);
}
// A Buffer view over `u8`, without copying.
function asBuffer(u8) {
  return Buffer.isBuffer(u8) ? u8 : Buffer.from(u8.buffer, u8.byteOffset, u8.byteLength);
}

// ---------------------------------------------------------------------------
// Socket: metadata and the idle timer of one connection. A listener's socket
// serves every request of its TCP connection. Other transports have no such
// connection, so their sockets last for one exchange.
const kOwner = Symbol('kOwner');
const kTimer = Symbol('kTimer');
const kInboundTls = Symbol('kInboundTls');
const kConnection = Symbol('kConnection');

// Open listener sockets by the host's connection ID, which is never reused.
// The host reports the end of each one, so its connection limit bounds this.
const connections = new Map();

function setInboundTls(socket, info) {
  socket[kInboundTls] = info;
  socket.encrypted = true;
  socket.authorized = false;
  socket.alpnProtocol = info.alpn ? 'http/1.1' : false;
  socket.servername = info.servername || false;
}

function socketTimerFired(socket) {
  socket[kTimer] = null;
  if (socket.destroyed) return;
  const owner = socket[kOwner];
  if (owner instanceof ServerResponse) owner.emit('timeout', socket);
  socket.emit('timeout');
}

class Socket extends EventEmitter {
  constructor(info, packet = undefined, address = undefined) {
    super();
    if (info === kListener) {
      const remoteAddress = packet[3];
      this.remoteAddress = remoteAddress;
      this.remotePort = packet[4];
      this.remoteFamily = remoteAddress.includes(':') ? 'IPv6' : 'IPv4';
      this.localAddress = address.address;
      this.localPort = address.port;
    } else {
      const encrypted = !!(info && info.encrypted);
      this.remoteAddress = info && info.remoteAddress !== undefined ? info.remoteAddress : '127.0.0.1';
      this.remotePort = info && info.remotePort !== undefined ? info.remotePort : 0;
      this.remoteFamily = info && info.remoteFamily !== undefined ? info.remoteFamily : 'IPv4';
      this.localAddress = info && info.localAddress !== undefined ? info.localAddress : '127.0.0.1';
      this.localPort = info && info.localPort !== undefined ? info.localPort : 0;
      if (encrypted) {
        this.encrypted = true;
        this.authorized = true;
        this.authorizationError = null;
        this.alpnProtocol = false;
        this.servername = info.servername || false;
      }
    }
    this.connecting = false;
    this.pending = false;
    this.readable = true;
    this.writable = true;
    this.destroyed = false;
    this.bytesRead = 0;
    this.bytesWritten = 0;
    this.timeout = 0;
    this[kOwner] = null;
    this[kTimer] = null;
    // Zero when the socket belongs to a single exchange.
    this[kConnection] = info === kListener ? packet[8] || 0 : 0;
  }
  get readyState() { return this.destroyed ? 'closed' : 'open'; }
  setTimeout(msecs, callback) {
    msecs = getTimerDuration(msecs, 'msecs');
    if (typeof callback === 'function') {
      if (msecs === 0) this.removeListener('timeout', callback);
      else this.once('timeout', callback);
    }
    this.timeout = msecs;
    this._arm();
    return this;
  }
  _arm() {
    const t = this[kTimer];
    if (t !== null) { this[kTimer] = null; timerClear(t); }
    if (this.timeout > 0 && !this.destroyed) {
      const timer = timerSet(socketTimerFired, this.timeout, this);
      if (timer && typeof timer.unref === 'function') timer.unref();
      this[kTimer] = timer;
    }
  }
  // Activity: restart a pending idle timer.
  _touch() {
    if (this.timeout > 0 && !this.destroyed) {
      const t = this[kTimer];
      if (t !== null && typeof t.refresh === 'function') t.refresh();
      else this._arm();
    }
  }
  _clearTimer() {
    const t = this[kTimer];
    if (t !== null) { this[kTimer] = null; timerClear(t); }
    this.timeout = 0;
  }
  // Marks the socket closed without touching its owner.
  _close(hadError) {
    if (this.destroyed) return;
    this.destroyed = true;
    this.readable = false;
    this.writable = false;
    this._clearTimer();
    const id = this[kConnection];
    // Unless the host has reported the end already, ask it to close the
    // connection. A reply it accepted before this is still sent.
    if (id !== 0 && connections.delete(id)) controlListener(49, listenEncoder.encode(String(id)), null);
    nextTick(emitSocketClose, this, !!hadError);
  }
  destroy(error) {
    if (this.destroyed) return this;
    const owner = this[kOwner];
    if (owner !== null && !owner.destroyed) owner.destroy(error);
    this._close(error != null);
    return this;
  }
  destroySoon() { return this.destroy(); }
  end(data, encoding, callback) {
    if (typeof data === 'function') callback = data;
    else if (typeof encoding === 'function') callback = encoding;
    this.destroy();
    if (typeof callback === 'function') nextTick(callback);
    return this;
  }
  write(data, encoding, callback) {
    if (typeof encoding === 'function') callback = encoding;
    if (typeof callback === 'function') nextTick(callback);
    return true;
  }
  address() {
    return { address: this.localAddress, family: this.remoteFamily, port: this.localPort };
  }
  setNoDelay() { return this; }
  setKeepAlive() { return this; }
  setEncoding() { return this; }
  ref() { return this; }
  unref() { return this; }
  cork() {}
  uncork() {}
  pause() { return this; }
  resume() { return this; }
  getPeerCertificate() { return this.encrypted ? {} : null; }
  getProtocol() {
    const tls = this[kInboundTls];
    return tls ? tls.protocol : this.encrypted ? 'TLSv1.3' : null;
  }
  getCipher() {
    if (!this.encrypted) return null;
    const tls = this[kInboundTls];
    const name = tls ? tls.cipher : 'TLS_AES_128_GCM_SHA256';
    return name ? { name, standardName: name, version: this.getProtocol() } : null;
  }
}
function emitSocketClose(socket, hadError) { socket.emit('close', hadError); }

// ---------------------------------------------------------------------------
// Agent. Connections belong to the fetch transport, so the pools stay empty;
// the options are kept for code that reads or keys on them.
class Agent extends EventEmitter {
  constructor(options) {
    super();
    this.defaultPort = 80;
    this.protocol = 'http:';
    this.options = { __proto__: null, ...options };
    if (this.options.noDelay === undefined) this.options.noDelay = true;
    this.options.path = null;
    this.requests = { __proto__: null };
    this.sockets = { __proto__: null };
    this.freeSockets = { __proto__: null };
    this.keepAliveMsecs = this.options.keepAliveMsecs || 1000;
    this.keepAlive = this.options.keepAlive || false;
    this.maxSockets = this.options.maxSockets || Agent.defaultMaxSockets;
    this.maxFreeSockets = this.options.maxFreeSockets || 256;
    const scheduling = this.options.scheduling || 'lifo';
    if (scheduling !== 'fifo' && scheduling !== 'lifo') {
      throw makeNodeError(TypeError, 'ERR_INVALID_ARG_VALUE',
        "The argument 'scheduling' must be one of: 'fifo', 'lifo'. Received '" + String(scheduling) + "'");
    }
    this.scheduling = scheduling;
    const maxTotalSockets = this.options.maxTotalSockets;
    if (maxTotalSockets !== undefined) {
      if (typeof maxTotalSockets !== 'number') throw ERR_INVALID_ARG_TYPE('maxTotalSockets', 'of type number', maxTotalSockets);
      if (!(maxTotalSockets > 0)) throw ERR_OUT_OF_RANGE('maxTotalSockets', '> 0', maxTotalSockets);
      this.maxTotalSockets = maxTotalSockets;
    } else {
      this.maxTotalSockets = Infinity;
    }
    this.totalSocketCount = 0;
    if (this.options.timeout !== undefined) this.timeout = this.options.timeout;
  }
  getName(options = {}) {
    let name = options.host || 'localhost';
    name += ':';
    if (options.port) name += options.port;
    name += ':';
    if (options.localAddress) name += options.localAddress;
    if (options.family === 4 || options.family === 6) name += ':' + options.family;
    if (options.socketPath) name += ':' + options.socketPath;
    return name;
  }
  // The transport connects; ClientRequest never calls these.
  addRequest() {}
  createSocket(req, options, cb) { nextTick(cb, null, new Socket(options)); }
  createConnection(options, cb) {
    const socket = new Socket(options);
    if (typeof cb === 'function') nextTick(cb, null, socket);
    return socket;
  }
  removeSocket() {}
  keepSocketAlive(socket) { return true; }
  reuseSocket(socket, req) { req.reusedSocket = true; }
  destroy() {
    this.requests = { __proto__: null };
    this.sockets = { __proto__: null };
    this.freeSockets = { __proto__: null };
    this.totalSocketCount = 0;
  }
}
Agent.defaultMaxSockets = Infinity;

let defaultHttpAgent = new Agent({ keepAlive: true, scheduling: 'lifo', timeout: 5000 });
export { defaultHttpAgent as globalAgent };

// ---------------------------------------------------------------------------
// IncomingMessage.
const kReader = Symbol('kReader');
const kReqFlags = Symbol('kReqFlags');
const R_PULLING = 1;
const R_NO_BODY = 2;
const R_QUIET = 4;
const kOnRead = Symbol('kOnRead');
const kOnReadError = Symbol('kOnReadError');
const kExchange = Symbol('kExchange');
const kHeaders = Symbol('kHeaders');
const kHeadersCount = Symbol('kHeadersCount');
const kHeadersDistinct = Symbol('kHeadersDistinct');
const kTrailers = Symbol('kTrailers');
const kTrailersCount = Symbol('kTrailersCount');
const kTrailersDistinct = Symbol('kTrailersDistinct');
const openPacket = __es.node_http_open;
const decodePacket = __es.node_http_decode;

// 3-arg scalar fast path for IncomingMessage.prototype.headers.
function collectIncomingHeaders(msg, dest, count) {
  const raw = msg.rawHeaders;
  if (intact && intact(httpHooks.token) && getPrototypeOf(msg) === IncomingMessageProto &&
      matches(msg, '_addHeaderLine')) {
    const join = (matches(msg, 'joinDuplicateHeaders', undefined) || matches(msg, 'joinDuplicateHeaders', false))
      ? false : matches(msg, 'joinDuplicateHeaders', true) ? true : null;
    if (join !== null) {
      const limit = count - 1;
      const fold = headerName;
      for (let i = 0; i < limit; i += 2) {
        const field = raw[i];
        const value = raw[i + 1];
        const name = fold && typeof field === 'string' ? fold(field) : undefined;
        const lower = name === undefined ? asciiLower(field) : name;
        const existing = dest[lower];
        if (existing === undefined && lower !== 'set-cookie') dest[lower] = value;
        else addRepeatedHeader(lower, value, dest, existing, join);
      }
      return true;
    }
  }
  return collectHeaders(msg, raw, count, dest);
}

function collectHeaders(msg, raw, count, dest) {
  if (intact && intact(httpHooks.token) && getPrototypeOf(msg) === IncomingMessageProto &&
      matches(msg, '_addHeaderLine')) {
    const join = (matches(msg, 'joinDuplicateHeaders', undefined) || matches(msg, 'joinDuplicateHeaders', false))
      ? false : matches(msg, 'joinDuplicateHeaders', true) ? true : null;
    if (join !== null) {
      const limit = count - 1;
      const fold = headerName;
      for (let i = 0; i < limit; i += 2) {
        const field = raw[i];
        const value = raw[i + 1];
        const name = fold && typeof field === 'string' ? fold(field) : undefined;
        const lower = name === undefined ? asciiLower(field) : name;
        const existing = dest[lower];
        if (existing === undefined && lower !== 'set-cookie') dest[lower] = value;
        else addRepeatedHeader(lower, value, dest, existing, join);
      }
      return true;
    }
  }
  for (let i = 0; i + 1 < count; i += 2) {
    const add = msg._addHeaderLine;
    const field = raw[i], value = raw[i + 1];
    if (add === addIncomingHeader) {
      const name = headerName && typeof field === 'string' ? headerName(field) : undefined;
      const lower = name === undefined ? asciiLower(field) : name;
      const join = msg.joinDuplicateHeaders;
      const existing = dest[lower];
      if (existing === undefined && lower !== 'set-cookie') dest[lower] = value;
      else addRepeatedHeader(lower, value, dest, existing, join);
    } else call3(add, msg, field, value, dest);
  }
  return false;
}

function addIncomingLine(msg, field, value, dest) {
  // Hyper has already folded the name. The native token check also
  // handles applications changing its case through rawHeaders.
  const name = headerName && typeof field === 'string' ? headerName(field) : undefined;
  addLowerHeaderLine(name === undefined ? asciiLower(field) : name, value, dest, msg.joinDuplicateHeaders);
}

// Duplicates of these are dropped (lib/_http_incoming.js matchKnownFields).
function isSingleValueHeader(lower) {
  switch (lower) {
    case 'content-type': case 'content-length': case 'user-agent': case 'referer':
    case 'host': case 'authorization': case 'proxy-authorization': case 'if-modified-since':
    case 'if-unmodified-since': case 'from': case 'location': case 'max-forwards':
    case 'retry-after': case 'etag': case 'last-modified': case 'server': case 'age':
    case 'expires':
      return true;
  }
  return false;
}

function addHeaderLine(field, value, dest, joinDuplicates) {
  addLowerHeaderLine(asciiLower(field), value, dest, joinDuplicates);
}

function addLowerHeaderLine(lower, value, dest, joinDuplicates) {
  addRepeatedHeader(lower, value, dest, dest[lower], joinDuplicates);
}

// `existing` is the current value of dest[lower].
function addRepeatedHeader(lower, value, dest, existing, joinDuplicates) {
  if (lower === 'set-cookie') {
    if (existing === undefined) dest[lower] = [value];
    else existing.push(value);
  } else if (existing === undefined) {
    dest[lower] = value;
  } else if (lower === 'cookie') {
    dest[lower] = existing + '; ' + value;
  } else if (joinDuplicates || !isSingleValueHeader(lower)) {
    dest[lower] = existing + ', ' + value;
  }
}

function webRead(msg, result) {
  if (msg[kReqFlags]) msg[kReqFlags] &= ~R_PULLING;
  if (msg.destroyed) return;
  if (result.done) {
    msg[kReader] = undefined;
    msg.complete = true;
    msg.push(null);
    return;
  }
  const value = result.value;
  const socket = msg.socket;
  if (socket) socket._touch();
  if (value === undefined || value.byteLength === 0) { msg._read(); return; }
  const chunk = asBuffer(value instanceof U8 ? value : toBytes(value));
  if (socket) socket.bytesRead += chunk.byteLength;
  if (msg.push(chunk)) msg._read();
}

function webReadError(msg, error) {
  if (msg[kReqFlags]) msg[kReqFlags] &= ~R_PULLING;
  msg[kReader] = undefined;
  if (msg.destroyed) return;
  const err = connResetException('aborted');
  err.cause = error;
  msg.destroy(err);
}

// Messages exchanged through fetch() present as HTTP/1.1.
function setHttp11(msg) {
  msg.httpVersionMajor = 1;
  msg.httpVersionMinor = 1;
  msg.httpVersion = '1.1';
}

function inheritMethods(Ctor, Super, MethodsClass) {
  Object.setPrototypeOf(Ctor.prototype, Super.prototype);
  Object.setPrototypeOf(Ctor, Super);
  const descs = Object.getOwnPropertyDescriptors(MethodsClass.prototype);
  delete descs.constructor;
  Object.defineProperties(Ctor.prototype, descs);
}

function initIncoming(msg, count) {
  msg[kHeadersCount] = count;
}

// ES5-callable constructor so both `class X extends IncomingMessage` and
// `util.inherits(X, IncomingMessage)` + `IncomingMessage.call(this, socket)` work.
const kListenerHeaders = Symbol('kListenerHeaders');
function IncomingMessage(socket, source = undefined, rawHeaders = undefined) {
  if (!(this instanceof IncomingMessage)) return new IncomingMessage(socket);
  Readable.call(this, httpIncoming);
  this.socket = socket || null;
  this.httpVersionMajor = null;
  this.httpVersionMinor = null;
  this.httpVersion = null;
  this.complete = false;
  this.rawHeaders = source === kListenerHeaders ? rawHeaders : [];
  this.rawTrailers = [];
  initIncoming(this, 0);
  this.joinDuplicateHeaders = false;
  this.aborted = false;
  this.upgrade = false;
  this.url = '';
  this.method = null;
  this.statusCode = null;
  this.statusMessage = null;
  this.client = this.socket;
  this._consuming = false;
  this._dumped = false;
}

class _IncomingMessageMethods {
  get connection() { return this.socket; }
  set connection(value) { this.socket = value; }

  // Node exposes these as non-enumerable accessors. Keep the raw packet
  // authoritative until first access, including changes to its values.
  // Pushing more pairs afterwards cannot add fields to the wire message.
  get headers() {
    let headers = this[kHeaders];
    if (headers) return headers;
    const count = this[kHeadersCount];
    if (count > 0 && count <= 16 && openPacket !== undefined && intact && intact(httpHooks.token)) {
      const fast = openPacket(undefined, this, count, IncomingMessageProto);
      if (fast !== undefined) {
        this[kHeaders] = fast;
        return fast;
      }
    }
    this[kHeaders] = headers = {};
    if (count && !collectIncomingHeaders(this, headers, count)) {
      return this[kHeaders];
    }
    return headers;
  }
  set headers(value) { this[kHeaders] = value; }
  get trailers() {
    let trailers = this[kTrailers];
    if (trailers) return trailers;
    this[kTrailers] = trailers = {};
    const count = this[kTrailersCount];
    if (count && !collectHeaders(this, this.rawTrailers, count, trailers)) {
      return this[kTrailers];
    }
    return trailers;
  }
  set trailers(value) { this[kTrailers] = value; }

  get headersDistinct() {
    if (this[kHeadersDistinct]) return this[kHeadersDistinct];
    const dest = this[kHeadersDistinct] = { __proto__: null };
    const raw = this.rawHeaders;
    for (let i = 0; i < this[kHeadersCount]; i += 2)
      this._addHeaderLineDistinct(raw[i], raw[i + 1], dest);
    return this[kHeadersDistinct];
  }
  set headersDistinct(value) { this[kHeadersDistinct] = value; }
  get trailersDistinct() {
    if (this[kTrailersDistinct]) return this[kTrailersDistinct];
    const dest = this[kTrailersDistinct] = { __proto__: null };
    const raw = this.rawTrailers;
    const count = this[kTrailersCount] || 0;
    for (let i = 0; i < count; i += 2)
      this._addHeaderLineDistinct(raw[i], raw[i + 1], dest);
    return this[kTrailersDistinct];
  }
  set trailersDistinct(value) { this[kTrailersDistinct] = value; }

  _addHeaderLineDistinct(field, value, dest) {
    const lower = field.toLowerCase();
    const list = dest[lower];
    if (list) list.push(value);
    else dest[lower] = [value];
  }

  setTimeout(msecs, callback) {
    if (typeof callback === 'function') this.on('timeout', callback);
    if (this.socket) this.socket.setTimeout(msecs);
    return this;
  }

  _addHeaderLines(headers, n) {
    if (headers && headers.length) {
      let dest;
      if (this.complete) {
        this.rawTrailers = headers;
        this[kTrailersCount] = n;
        dest = this[kTrailers];
      } else {
        this.rawHeaders = headers;
        this[kHeadersCount] = n;
        dest = this[kHeaders];
      }
      if (dest) collectHeaders(this, headers, n, dest);
    }
  }
  _addHeaderLine(field, value, dest) { addIncomingLine(this, field, value, dest); }

  // Headers of a Web Headers object; Set-Cookie lines stay separate.
  _setWebHeaders(webHeaders) {
    const raw = this.rawHeaders;
    const dest = this.headers;
    const join = this.joinDuplicateHeaders;
    const cookies = typeof webHeaders.getSetCookie === 'function' ? webHeaders.getSetCookie() : null;
    for (const entry of webHeaders) {
      const name = entry[0];
      if (cookies !== null && name === 'set-cookie') continue;
      raw.push(name, entry[1]);
      addHeaderLine(name, entry[1], dest, join);
    }
    if (cookies !== null) {
      for (let i = 0; i < cookies.length; i++) {
        raw.push('set-cookie', cookies[i]);
        addHeaderLine('set-cookie', cookies[i], dest, join);
      }
    }
    this[kHeadersCount] = raw.length;
  }

  // Body from a WHATWG ReadableStream (or none for null).
  _setWebBody(stream) {
    if (stream === null || stream === undefined) {
      this[kReqFlags] |= R_NO_BODY;
      return;
    }
    this[kReader] = stream.getReader();
    const self = this;
    this[kOnRead] = function onRead(result) { webRead(self, result); };
    this[kOnReadError] = function onReadError(error) { webReadError(self, error); };
  }

  _read() {
    if (this[kReqFlags] & R_PULLING) return;
    const exchange = this[kExchange];
    if (exchange) {
      if (this.destroyed || this.complete) return;
      this._consuming = true;
      const first = exchange.first;
      if (first !== null) {
        exchange.first = null;
        listenerData(this, first);
      } else if (exchange.streamingInput) {
        this[kReqFlags] |= R_PULLING;
        if (listenerOp(34, exchange, null) === -1) exchange.res.destroy();
      } else {
        this.complete = true;
        this.push(null);
      }
      return;
    }
    const reader = this[kReader];
    if (reader === undefined) {
      if ((this[kReqFlags] & R_NO_BODY) && !this.complete) {
        this.complete = true;
        this.push(null);
      }
      return;
    }
    this._consuming = true;
    this[kReqFlags] |= R_PULLING;
    let p;
    try {
      p = reader.read();
    } catch (error) {
      webReadError(this, error);
      return;
    }
    p.then(this[kOnRead], this[kOnReadError]);
  }

  _destroy(err, cb) {
    const exchange = this[kExchange];
    if (exchange) {
      exchange.first = null;
      this[kExchange] = null;
    }
    const reader = this[kReader];
    if (reader !== undefined) {
      this[kReader] = undefined;
      try { reader.cancel(err).then(noop, noop); } catch {}
    }
    if (!(this[kReqFlags] & R_QUIET) && (!this.readableEnded || !this.complete)) {
      this.aborted = true;
      this.emit('aborted');
    }
    // As in Node.js, an unobserved error does not surface as 'error'.
    cb(err && this.listenerCount('error') > 0 ? err : null);
  }

  // Discards a body nobody reads.
  _dump() {
    if (!this._dumped) {
      this._dumped = true;
      this.removeAllListeners('data');
      this.resume();
    }
  }
}
inheritMethods(IncomingMessage, Readable, _IncomingMessageMethods);
for (const key of ['headers', 'headersDistinct', 'trailers', 'trailersDistinct']) {
  Object.defineProperty(IncomingMessage.prototype, key, { configurable: false });
}
const IncomingMessageProto = IncomingMessage.prototype;
const getIncomingHeaders = lookupGetter.call(IncomingMessageProto, 'headers');
const addIncomingHeader = IncomingMessageProto._addHeaderLine;
const requestDestroy = IncomingMessageProto._destroy;

// ---------------------------------------------------------------------------
// OutgoingMessage: a case-insensitive header map with original names.
const kOutHeaders = Symbol('kOutHeaders');
const kChunks = Symbol('kChunks');
const kChunkBytes = Symbol('kChunkBytes');
const kCtl = Symbol('kCtl');
const kPendingCb = Symbol('kPendingCb');
const kResFlags = Symbol('kResFlags');
const O_STREAMING = 1;
const O_ENDING = 2;
const O_TURN_BUFFER = 4;
const O_HAS_TE = 8;
const O_COMPLEX_HEADERS = 16;
const O_IN_TURN_QUEUE = 32;

function headerEntries(msg) {
  let headers = msg[kOutHeaders];
  if (headers === null) headers = msg[kOutHeaders] = { __proto__: null };
  return headers;
}

// A ReadableStream body fed by the message's _write calls; pull() releases a
// write callback held back by a full queue.
function makeBodyStream(msg) {
  return new globalThis.ReadableStream({
    start(controller) { msg[kCtl] = controller; },
    pull() {
      const cb = msg[kPendingCb];
      if (cb != null) { msg[kPendingCb] = null; cb(); }
    },
    cancel(reason) {
      msg[kCtl] = null;
      const cb = msg[kPendingCb];
      msg[kPendingCb] = null;
      msg._bodyCanceled(reason);
      if (cb != null) cb();
    },
  }, { highWaterMark: 65536, size(chunk) { return chunk.byteLength; } });
}

function enqueueBody(msg, bytes, cb) {
  const ctl = msg[kCtl];
  if (ctl == null) { cb(); return; }
  try {
    ctl.enqueue(bytes);
  } catch {
    cb();
    return;
  }
  if (ctl.desiredSize > 0) cb();
  else msg[kPendingCb] = cb;
}

function closeBody(msg, error) {
  const ctl = msg[kCtl];
  if (ctl == null) return;
  msg[kCtl] = null;
  try {
    if (error === undefined) ctl.close();
    else ctl.error(error);
  } catch {}
  const cb = msg[kPendingCb];
  if (cb != null) { msg[kPendingCb] = null; cb(); }
}

function initOutgoing(msg) {
  msg[kOutHeaders] = null;
  msg[kResFlags] = 0;
}

// Bounded 2-slot immutable outgoing header pair cache for repeated
// res.setHeader(name, value) calls with identical short primitive strings.
let outHdrName0 = null, outHdrVal0 = null, outHdrKey0 = '', outHdrPair0 = null;
let outHdrName1 = null, outHdrVal1 = null, outHdrKey1 = '', outHdrPair1 = null;
let outHdrTurn = 0;

function OutgoingMessage() {
  if (!(this instanceof OutgoingMessage)) return new OutgoingMessage();
  Writable.call(this, httpOutgoing);
  this.sendDate = false;
  this.chunkedEncoding = false;
  this.shouldKeepAlive = true;
  this.useChunkedEncodingByDefault = true;
  this.strictContentLength = false;
  this.maxRequestsOnConnectionReached = false;
  this._last = false;
  this._header = null;
  this._headerSent = false;
  this._hasBody = true;
  this._trailer = '';
  this.socket = null;
  initOutgoing(this);
}

class _OutgoingMessageMethods {

  get connection() { return this.socket; }
  set connection(value) { this.socket = value; }
  get headersSent() { return !!this._header || (this[kResFlags] & O_TURN_BUFFER) !== 0; }
  get finished() { return this.writableEnded; }

  setTimeout(msecs, callback) {
    // The socket can outlive this message, so it must not keep the callback.
    if (typeof callback === 'function') this.once('timeout', callback);
    const socket = this.socket;
    if (socket && (!socket[kConnection] || socket[kOwner] === this)) socket.setTimeout(msecs);
    return this;
  }

  setHeader(name, value) {
    if (this._header || (this[kResFlags] & O_TURN_BUFFER)) throw ERR_HTTP_HEADERS_SENT('set');
    let key, pair;
    if (typeof name === 'string' && name.length !== 0 && typeof value === 'string' &&
        headerName && invalidHeaderChar && intact && intact(stringHooks.token)) {
      if (name === outHdrName0 && value === outHdrVal0) {
        key = outHdrKey0;
        pair = outHdrPair0;
      } else if (name === outHdrName1 && value === outHdrVal1) {
        key = outHdrKey1;
        pair = outHdrPair1;
      } else {
        key = headerName(name);
        if (key === undefined) throw ERR_INVALID_HTTP_TOKEN('Header name', name);
        if (invalidHeaderChar(value)) throw ERR_INVALID_CHAR('header content', name);
        pair = [name, value];
        if (name.length <= 64 && value.length <= 128) {
          if (outHdrTurn === 0) {
            outHdrName0 = name; outHdrVal0 = value; outHdrKey0 = key; outHdrPair0 = pair;
            outHdrTurn = 1;
          } else {
            outHdrName1 = name; outHdrVal1 = value; outHdrKey1 = key; outHdrPair1 = pair;
            outHdrTurn = 0;
          }
        }
      }
      if (key === 'transfer-encoding') this[kResFlags] |= O_HAS_TE;
    } else {
      key = validateOutgoingHeader(name, value);
      if (key === undefined) key = asciiLower(name);
      if (key === 'transfer-encoding') this[kResFlags] |= O_HAS_TE;
      if (typeof value !== 'string') this[kResFlags] |= O_COMPLEX_HEADERS;
      pair = [name, value];
    }
    let headers = this[kOutHeaders];
    if (headers === null) {
      if (key === 'content-type') {
        this[kOutHeaders] = { __proto__: null, 'content-type': pair };
        return this;
      }
      headers = this[kOutHeaders] = { __proto__: null };
    }
    headers[key] = pair;
    return this;
  }

  setHeaders(headers) {
    if (this._header || (this[kResFlags] & O_TURN_BUFFER)) throw ERR_HTTP_HEADERS_SENT('set');
    if (!headers || ArrayIsArray(headers) || typeof headers.keys !== 'function' || typeof headers.get !== 'function') {
      throw ERR_INVALID_ARG_TYPE('headers', 'an instance of Headers or Map', headers);
    }
    const cookies = [];
    for (const entry of headers) {
      const key = entry[0];
      if (asciiLower(key) === 'set-cookie') {
        if (ArrayIsArray(entry[1])) for (let i = 0; i < entry[1].length; i++) cookies.push(entry[1][i]);
        else cookies.push(entry[1]);
      } else {
        this.setHeader(key, entry[1]);
      }
    }
    if (cookies.length) this.setHeader('set-cookie', cookies);
    return this;
  }

  appendHeader(name, value) {
    if (this._header || (this[kResFlags] & O_TURN_BUFFER)) throw ERR_HTTP_HEADERS_SENT('append');
    let key;
    if (typeof name === 'string' && name.length !== 0 && typeof value === 'string' &&
        headerName && invalidHeaderChar && intact && intact(stringHooks.token)) {
      key = headerName(name);
      if (key === undefined) throw ERR_INVALID_HTTP_TOKEN('Header name', name);
      if (invalidHeaderChar(value)) throw ERR_INVALID_CHAR('header content', name);
    } else {
      const lower = validateOutgoingHeader(name, value);
      key = lower === undefined ? asciiLower(name) : lower;
    }
    if (key === 'transfer-encoding') this[kResFlags] |= O_HAS_TE;
    let headers = this[kOutHeaders];
    if (headers === null) headers = this[kOutHeaders] = { __proto__: null };
    const existing = headers[key];
    if (existing === undefined) {
      if (typeof value !== 'string') this[kResFlags] |= O_COMPLEX_HEADERS;
      headers[key] = [name, value];
    } else {
      this[kResFlags] |= O_COMPLEX_HEADERS;
      const prev = existing[1];
      const list = ArrayIsArray(prev) ? prev.slice() : [prev];
      if (ArrayIsArray(value)) for (let i = 0; i < value.length; i++) list.push(value[i]);
      else list.push(value);
      headers[key] = [existing[0], list];
    }
    return this;
  }

  getHeader(name) {
    if (typeof name !== 'string') throw ERR_INVALID_ARG_TYPE('name', 'of type string', name);
    const headers = this[kOutHeaders];
    if (headers === null) return undefined;
    const entry = headers[headerKey(name)];
    return entry && entry[1];
  }

  getHeaderNames() {
    const headers = this[kOutHeaders];
    return headers !== null ? ObjectKeys(headers) : [];
  }

  getRawHeaderNames() {
    const headers = this[kOutHeaders];
    if (headers === null) return [];
    const out = [];
    for (const key in headers) out.push(headers[key][0]);
    return out;
  }

  getHeaders() {
    const headers = this[kOutHeaders];
    const ret = { __proto__: null };
    if (headers !== null) {
      for (const key in headers) ret[key] = headers[key][1];
    }
    return ret;
  }

  hasHeader(name) {
    if (typeof name !== 'string') throw ERR_INVALID_ARG_TYPE('name', 'of type string', name);
    const headers = this[kOutHeaders];
    return headers !== null && headers[headerKey(name)] !== undefined;
  }

  removeHeader(name) {
    if (typeof name !== 'string') throw ERR_INVALID_ARG_TYPE('name', 'of type string', name);
    if (this._header || (this[kResFlags] & O_TURN_BUFFER)) throw ERR_HTTP_HEADERS_SENT('remove');
    const headers = this[kOutHeaders];
    if (headers !== null) {
      const k = headerKey(name);
      delete headers[k];
      if (k === 'transfer-encoding') this[kResFlags] &= ~O_HAS_TE;
    }
  }

  addTrailers(headers) {
    const keys = ObjectKeys(headers);
    for (let i = 0; i < keys.length; i++) {
      const field = ArrayIsArray(headers) ? headers[keys[i]][0] : keys[i];
      const value = ArrayIsArray(headers) ? headers[keys[i]][1] : headers[field];
      validateHeaderName(field, 'Trailer name');
      if (checkInvalidHeaderChar(value)) throw ERR_INVALID_CHAR('trailer content', field);
      this._trailer += field + ': ' + value + '\r\n';
    }
  }

  // Header lines in the HTTP/1.1 wire form, for code reading _header.
  _renderHeaders(firstLine) {
    let out = firstLine + '\r\n';
    const headers = this[kOutHeaders];
    if (headers !== null) {
      for (const key in headers) {
        const entry = headers[key];
        const value = entry[1];
        if (ArrayIsArray(value)) for (let i = 0; i < value.length; i++) out += entry[0] + ': ' + value[i] + '\r\n';
        else out += entry[0] + ': ' + value + '\r\n';
      }
    }
    return out + '\r\n';
  }

  // [[name, value], ...] for fetch Headers, skipping transport-owned names.
  _webHeaderList(isRequest) {
    const list = [];
    const headers = this[kOutHeaders];
    if (headers === null) return list;
    for (const key in headers) {
      if (isRequest ? isTransportRequestHeader(key) : isTransportResponseHeader(key)) continue;
      const entry = headers[key];
      const value = entry[1];
      if (ArrayIsArray(value)) {
        if (key === 'cookie') {
          list.push([entry[0], value.join('; ')]);
        } else {
          for (let i = 0; i < value.length; i++) list.push([entry[0], String(value[i])]);
        }
      } else {
        list.push([entry[0], String(value)]);
      }
    }
    return list;
  }

  _implicitHeader() {
    if (!this._header) this._header = this._renderHeaders('');
  }

  _startBodyStream() {}
  _bodyCanceled() {}

  flushHeaders() {
    const flags = this[kResFlags];
    if ((flags & O_TURN_BUFFER) !== 0 && this[kExchange]) {
      flushTurnExchange(this, this[kExchange]);
      return;
    }
    if (this._header === null && (flags & (O_HAS_TE | O_COMPLEX_HEADERS)) === 0 &&
        this[kExchange] && startStreamHead(this)) return;
    if (!this._header) this._implicitHeader();
    if (!this.writableEnded) this._startBodyStream();
  }

  write(chunk, encoding, callback) {
    if (!this._header && !this.writableEnded && !this.destroyed) {
      this._implicitHeader();
    }
    return call3(Writable.prototype.write, this, chunk, encoding, callback);
  }

  end(chunk, encoding, callback) {
    const rflags = this[kResFlags];
    if (this._header === null && (rflags & (O_STREAMING | O_ENDING | O_TURN_BUFFER)) === 0 &&
        (chunk === undefined || chunk === null || typeof chunk === 'string' ||
          (nativeIsUint8Array !== null ? nativeIsUint8Array(chunk) : chunk instanceof U8)) &&
        (encoding === undefined || typeof encoding === 'function') &&
        endInOneStep(this, chunk == null ? '' : chunk)) {
      releaseExchange(this[kExchange]);
      const cb = encoding === undefined ? callback : encoding;
      if (cb === undefined) nextTick(httpPacketFinishNT, this);
      else finishHttpPacket(this, cb);
      return this;
    }
    if ((rflags & O_TURN_BUFFER) !== 0) {
      const exchange = this[kExchange];
      if (exchange) {
        if (tryCollapseTurnEnd(this, exchange, chunk, encoding, callback)) return this;
        flushTurnExchange(this, exchange);
      }
    }
    if (typeof chunk === 'function') { callback = chunk; chunk = null; encoding = undefined; }
    else if (typeof encoding === 'function') { callback = encoding; encoding = undefined; }
    if (this.writableEnded) {
      if (typeof callback === 'function') {
        if (!this.writableFinished) this.once('finish', callback);
        else nextTick(callback, makeNodeError(Error, 'ERR_STREAM_ALREADY_FINISHED', 'Cannot call end after a stream was finished'));
      }
      return this;
    }
    if (!this._header && !this.destroyed) this._implicitHeader();
    this[kResFlags] |= O_ENDING;
    if (chunk !== null && chunk !== undefined) {
      if (typeof chunk === 'string' && encoding === undefined && this[kExchange] &&
          endListenerString(this, chunk)) chunk = null;
      Writable.prototype.end.call(this, chunk, encoding || undefined, callback);
    } else Writable.prototype.end.call(this, callback);
    return this;
  }

  _write(chunk, encoding, cb) {
    const bytes = toBytes(chunk, encoding);
    if (bytes.byteLength === 0 || !this._hasBody) { cb(); return; }
    if (this.socket) this.socket.bytesWritten += bytes.byteLength;
    if (this[kResFlags] & O_STREAMING) {
      enqueueBody(this, bytes, cb);
      return;
    }
    let chunks = this[kChunks];
    if (!chunks) { chunks = this[kChunks] = []; this[kChunkBytes] = 0; }
    chunks.push(bytes);
    this[kChunkBytes] += bytes.byteLength;
    cb();
  }

  // The buffered body (null when empty), released from the message.
  _takeBody() {
    const chunks = this[kChunks];
    if (!chunks) return null;
    const total = this[kChunkBytes];
    this[kChunks] = null;
    this[kChunkBytes] = 0;
    if (total === 0) return null;
    if (chunks.length === 1) return chunks[0];
    return Buffer.concat(chunks, total);
  }

  // Moves buffered chunks into the streaming body.
  _drainBufferedIntoStream() {
    const chunks = this[kChunks];
    if (!chunks) return;
    this[kChunks] = null;
    this[kChunkBytes] = 0;
    const ctl = this[kCtl];
    if (ctl == null) return;
    for (let i = 0; i < chunks.length; i++) ctl.enqueue(chunks[i]);
  }

  assignSocket(socket) { this.socket = socket; this.emit('socket', socket); }
  detachSocket() { this.socket = null; }
}
inheritMethods(OutgoingMessage, Writable, _OutgoingMessageMethods);
const originalWebHeaderList = OutgoingMessage.prototype._webHeaderList;

// ---------------------------------------------------------------------------
// ClientRequest.
const kAbort = Symbol('kAbort');
const kDispatched = Symbol('kDispatched');
const kTarget = Symbol('kTarget');
const kSocket = Symbol('kSocket');
const kSignal = Symbol('kSignal');
const kDone = Symbol('kDone');

function emitSocketNT(req) {
  if (req.destroyed) return;
  const socket = req[kSocket];
  req.socket = socket;
  req.emit('socket', socket);
}
function emitAbortNT(req) { req.emit('abort'); }
function socketTimeoutForward() {
  const owner = this[kOwner];
  if (owner !== null) owner._onSocketTimeout();
}
function closeAfterResponseNT(req) {
  req[kDone] = true;
  if (!req.destroyed) req.destroy();
}
function responseOnEnd() {
  const req = this.req;
  if (req) {
    req[kSocket]._clearTimer();
    nextTick(closeAfterResponseNT, req);
  }
}

function mapFetchError(error) {
  if (error !== null && typeof error === 'object') {
    if (error.name === 'AbortError') return error;
    const cause = error.cause;
    if (cause !== null && typeof cause === 'object' && typeof cause.code === 'string') return cause;
    if (typeof error.code === 'string') return error;
  }
  const message = error !== null && typeof error === 'object' && error.message ? error.message : String(error);
  const err = makeNodeError(Error, 'ECONNRESET', message);
  err.cause = error;
  return err;
}

class ClientRequest extends OutgoingMessage {
  constructor(input, options, cb) {
    super();
    if (typeof input === 'string') {
      input = urlToHttpOptions(new URL(input));
    } else if (isURL(input)) {
      input = urlToHttpOptions(input);
    } else {
      cb = options;
      options = input;
      input = null;
    }
    if (typeof options === 'function') {
      cb = options;
      options = input || {};
    } else {
      options = ObjectAssign(input || {}, options);
    }

    let agent = options.agent;
    const defaultAgent = options._defaultAgent || defaultHttpAgent;
    if (agent === false) {
      agent = new defaultAgent.constructor();
    } else if (agent === null || agent === undefined) {
      if (typeof options.createConnection !== 'function') agent = defaultAgent;
    } else if (typeof agent.addRequest !== 'function') {
      throw ERR_INVALID_ARG_TYPE('options.agent', 'of type Agent-like Object, undefined, or false', agent);
    }
    this.agent = agent;

    const protocol = options.protocol || defaultAgent.protocol;
    let expectedProtocol = defaultAgent.protocol;
    if (this.agent && this.agent.protocol) expectedProtocol = this.agent.protocol;

    if (options.path) {
      const path = String(options.path);
      if (hasUnescapedPathChar(path)) {
        throw makeNodeError(TypeError, 'ERR_UNESCAPED_CHARACTERS', 'Request path contains unescaped characters');
      }
    }
    if (protocol !== expectedProtocol) {
      throw makeNodeError(TypeError, 'ERR_INVALID_PROTOCOL',
        'Protocol "' + protocol + '" not supported. Expected "' + expectedProtocol + '"');
    }

    const defaultPort = options.defaultPort || (this.agent && this.agent.defaultPort) || (protocol === 'https:' ? 443 : 80);
    const port = options.port = options.port || defaultPort || 80;
    const host = options.host = validateHost(options.hostname, 'hostname') ||
      validateHost(options.host, 'host') || 'localhost';
    const setHost = options.setHost === undefined || Boolean(options.setHost);

    this.socketPath = options.socketPath;
    this.timeout = undefined;
    if (options.timeout !== undefined) this.timeout = getTimerDuration(options.timeout, 'timeout');

    const signal = options.signal;
    if (signal !== undefined && signal !== null) {
      if (typeof signal !== 'object' || !('aborted' in signal) || typeof signal.addEventListener !== 'function') {
        throw ERR_INVALID_ARG_TYPE('options.signal', 'an instance of AbortSignal', signal);
      }
    }

    let method = options.method;
    const methodIsString = typeof method === 'string';
    if (method !== null && method !== undefined && !methodIsString) {
      throw ERR_INVALID_ARG_TYPE('options.method', 'of type string', method);
    }
    if (methodIsString && method) {
      if (!checkIsHttpToken(method)) throw ERR_INVALID_HTTP_TOKEN('Method', method);
      method = this.method = method.toUpperCase();
    } else {
      method = this.method = 'GET';
    }

    if (options.joinDuplicateHeaders !== undefined && typeof options.joinDuplicateHeaders !== 'boolean') {
      throw ERR_INVALID_ARG_TYPE('options.joinDuplicateHeaders', 'of type boolean', options.joinDuplicateHeaders);
    }
    this.joinDuplicateHeaders = options.joinDuplicateHeaders;

    this.path = options.path || '/';
    this.host = host;
    this.protocol = protocol;
    this.port = port;
    this.aborted = false;
    this.res = null;
    this.reusedSocket = false;
    this.maxHeadersCount = null;
    this.timeoutCb = null;
    this.upgradeOrConnect = false;
    this.parser = null;
    this.insecureHTTPParser = options.insecureHTTPParser;
    this.useChunkedEncodingByDefault = !(method === 'GET' || method === 'HEAD' || method === 'DELETE' ||
      method === 'OPTIONS' || method === 'TRACE' || method === 'CONNECT');
    this[kAbort] = null;
    this[kDispatched] = false;
    this[kSignal] = null;
    this[kDone] = false;

    if (cb) this.once('response', cb);

    const headersArray = ArrayIsArray(options.headers);
    if (!headersArray) {
      const headers = options.headers;
      if (headers) {
        const keys = ObjectKeys(headers);
        for (let i = 0; i < keys.length; i++) this.setHeader(keys[i], headers[keys[i]]);
      }
      if (host && !this.getHeader('host') && setHost) {
        let hostHeader = host;
        if (host.indexOf(':') !== -1 && host.charCodeAt(0) !== 91) hostHeader = '[' + host + ']';
        if (port && +port !== defaultPort) hostHeader += ':' + port;
        this.setHeader('Host', hostHeader);
      }
      if (options.auth && !this.getHeader('Authorization')) {
        this.setHeader('Authorization', 'Basic ' + Buffer.from(options.auth).toString('base64'));
      }
    } else {
      const raw = options.headers;
      if (raw.length && ArrayIsArray(raw[0])) {
        for (let i = 0; i < raw.length; i++) this.appendHeader(raw[i][0], raw[i][1]);
      } else {
        if (raw.length % 2 !== 0) {
          throw makeNodeError(TypeError, 'ERR_INVALID_ARG_VALUE', "The argument 'headers' is invalid. Received " + String(raw));
        }
        for (let i = 0; i < raw.length; i += 2) this.appendHeader(raw[i], raw[i + 1]);
      }
      if (options.auth && !this.getHeader('Authorization')) {
        this.setHeader('Authorization', 'Basic ' + Buffer.from(options.auth).toString('base64'));
      }
    }

    // Target URL: an absolute-form path (proxy style) is fetched directly.
    let target;
    const path = this.path;
    if (startsWithAsciiCI(path, 'http://') || startsWithAsciiCI(path, 'https://')) {
      target = path;
    } else {
      let hostPart = host;
      if (host.indexOf(':') !== -1 && host.charCodeAt(0) !== 91) hostPart = '[' + host + ']';
      target = protocol + '//' + hostPart + ':' + port + (path.charCodeAt(0) === 47 ? path : '/' + path);
    }
    this[kTarget] = target;

    const socket = new Socket({
      encrypted: protocol === 'https:',
      servername: protocol === 'https:' ? (options.servername || host) : undefined,
      remoteAddress: host,
      remotePort: +port,
      remoteFamily: host.indexOf(':') !== -1 ? 'IPv6' : 'IPv4',
    });
    socket[kOwner] = this;
    socket.on('timeout', socketTimeoutForward);
    this[kSocket] = socket;

    if (this.timeout !== undefined) socket.setTimeout(this.timeout);

    if (signal !== undefined && signal !== null) {
      const self = this;
      const onAbort = function onAbort() { self.destroy(makeAbortError(signal.reason)); };
      if (signal.aborted) {
        nextTick(onAbort);
      } else {
        signal.addEventListener('abort', onAbort, { once: true });
        this[kSignal] = { signal, onAbort };
      }
    }

    nextTick(emitSocketNT, this);
  }

  _onSocketTimeout() {
    const res = this.res;
    if (res !== null && !res.complete && res.listenerCount('timeout') > 0) res.emit('timeout');
    this.emit('timeout');
  }

  setTimeout(msecs, callback) {
    if (this[kDone]) return this;
    msecs = getTimerDuration(msecs, 'msecs');
    if (typeof callback === 'function') this.once('timeout', callback);
    this.timeout = msecs;
    this[kSocket].setTimeout(msecs);
    return this;
  }

  setNoDelay() {}
  setSocketKeepAlive() {}
  getRawHeaderNames() { return super.getRawHeaderNames(); }

  _implicitHeader() {
    if (!this._header) this._header = this._renderHeaders(this.method + ' ' + this.path + ' HTTP/1.1');
  }

  // flushHeaders() before end(): send now, streaming the rest of the body.
  _startBodyStream() {
    if (this[kDispatched] || this.destroyed) return;
    const method = this.method;
    if (method === 'GET' || method === 'HEAD' || typeof globalThis.ReadableStream !== 'function') {
      // fetch() sends no body for GET/HEAD; later writes are dropped.
      if (method === 'GET' || method === 'HEAD') {
        this._hasBody = false;
        if (this[kChunks]) this[kChunks] = null;
        this._dispatch(null, false);
      }
      return;
    }
    this[kResFlags] |= O_STREAMING;
    const stream = makeBodyStream(this);
    this._drainBufferedIntoStream();
    this._dispatch(stream, true);
  }

  _bodyCanceled(reason) {
    // fetch() stopped reading the upload; its own rejection reports why.
  }

  _final(cb) {
    if (this[kResFlags] & O_STREAMING) {
      closeBody(this);
      cb();
      return;
    }
    if (!this[kDispatched]) this._dispatch(this._takeBody(), false);
    cb();
  }

  _dispatch(body, duplex) {
    if (this[kDispatched]) return;
    this[kDispatched] = true;
    if (!this._header) this._implicitHeader();
    this._headerSent = true;
    if (this.socketPath) {
      this.destroy(makeNodeError(Error, 'ENOTSUP', 'socketPath (' + this.socketPath + ') is not supported by this runtime'));
      return;
    }
    const fetchFn = globalThis.fetch;
    if (typeof fetchFn !== 'function') {
      this.destroy(makeNodeError(Error, 'ENOTSUP', 'fetch() is unavailable in this runtime'));
      return;
    }
    const controller = new globalThis.AbortController();
    this[kAbort] = controller;
    const init = {
      method: this.method,
      headers: this._webHeaderList(true),
      signal: controller.signal,
      redirect: 'manual',
    };
    if (body !== null) {
      init.body = body;
      if (duplex) init.duplex = 'half';
    }
    let p;
    try {
      p = fetchFn(this[kTarget], init);
    } catch (error) {
      p = Promise.reject(error);
    }
    const self = this;
    p.then(function onFetchResponse(response) { self._onResponse(response); },
      function onFetchError(error) { self._onFetchError(error); });
  }

  _onResponse(response) {
    if (this.destroyed) {
      const b = response.body;
      if (b) b.cancel().then(noop, noop);
      return;
    }
    const socket = this[kSocket];
    socket._touch();
    const res = new IncomingMessage(socket);
    setHttp11(res);
    if (this.joinDuplicateHeaders) res.joinDuplicateHeaders = true;
    const status = response.status;
    res.statusCode = status;
    res.statusMessage = response.statusText || STATUS_CODES[status] || '';
    res._setWebHeaders(response.headers);
    res.req = this;
    res._setWebBody(this.method === 'HEAD' ? null : response.body);
    if (this.method === 'HEAD' && response.body) response.body.cancel().then(noop, noop);
    if (response.url) res.responseUrl = response.url;
    this.res = res;
    res.on('end', responseOnEnd);
    if (this.aborted || !this.emit('response', res)) res._dump();
  }

  _onFetchError(error) {
    if (this.destroyed) return;
    this.destroy(mapFetchError(error));
  }

  abort() {
    if (this.aborted) return;
    this.aborted = true;
    nextTick(emitAbortNT, this);
    this.destroy();
  }

  _destroy(err, cb) {
    const socket = this[kSocket];
    const sig = this[kSignal];
    if (sig !== null) {
      this[kSignal] = null;
      sig.signal.removeEventListener('abort', sig.onAbort);
    }
    const res = this.res;
    if (res === null) {
      const controller = this[kAbort];
      if (controller !== null && !this[kDone]) {
        try { controller.abort(err || makeAbortError()); } catch {}
      }
      if (!err && !this.aborted && !this[kDone]) err = connResetException('socket hang up');
    } else if (!res.complete) {
      res._dump();
      const controller = this[kAbort];
      if (controller !== null) {
        try { controller.abort(err || makeAbortError()); } catch {}
      }
      if (!res.destroyed) res.destroy(connResetException('aborted'));
    }
    closeBody(this, err || undefined);
    if (this[kChunks]) this[kChunks] = null;
    this[kAbort] = null;
    socket[kOwner] = null;
    if (!this[kDone] || err) socket._close(!!err);
    else socket._clearTimer();
    cb(err);
  }
}

// ---------------------------------------------------------------------------
// ServerResponse.
const kSink = Symbol('kSink');

// Fast 1-arg Tick-1 'finish' handler for endInOneStep responses without an
// end(..., cb) callback. Skips EventEmitter.prototype.emit('finish') and
// listener array cloning when resOnFinish is sole or paired with one handler
// (such as Nitro/Nuxt GracefulShutdown's `[resOnFinish, fn]`).
function httpPacketFinishNT(res) {
  const state = res._writableState;
  const flags = state[kWritableState];
  const ev = res._events;
  if ((flags & W_ON_FINISHED) === 0 && ev !== undefined &&
      res.emit === eventEmit && !res[kCapture]) {
    const fin = ev.finish;
    if (fin === resOnFinish) {
      state.pendingcb--;
      state[kWritableState] = flags | W_HTTP_FINISHED;
      const socket = res[kSocket];
      if (socket && socket[kConnection] && res.socket === socket) res.socket = null;
      nextTick(resFinishNT, res);
      return;
    }
    if (ArrayIsArray(fin) && fin.length === 2 && fin[0] === resOnFinish) {
      const second = fin[1];
      if (typeof second === 'function') {
        state.pendingcb--;
        state[kWritableState] = flags | W_HTTP_FINISHED;
        const socket = res[kSocket];
        if (socket && socket[kConnection] && res.socket === socket) res.socket = null;
        nextTick(resFinishNT, res);
        call0(second, res);
        return;
      }
    }
  }
  finishHttpGeneral(res, state);
}

// Destroys both messages of a finished exchange. Usually nothing is left to
// abort, which needs none of the callbacks of the general path. Each message
// still emits 'close' in its own tick.
function resFinishNT(res) {
  if (endPlan !== null) {
    const r = endPacket(endPlan, res, false);
    if (r === 1) {
      nextTick(emitHttpPairCloseNT, res, res.req);
      return;
    }
    if (r === 2) endPlan = null;
  }
  const req = res.req;
  if (req && intact && intact(httpHooks.token) && intact(streamHooks.token) &&
      getPrototypeOf(res) === ServerResponseProto && getPrototypeOf(req) === IncomingMessageProto &&
      !hasOwn(res, 'destroyed') && !hasOwn(res, 'destroy') && !hasOwn(res, '_destroy') && !hasOwn(res, '_readableState') &&
      !hasOwn(req, 'destroyed') && !hasOwn(req, 'destroy') && !hasOwn(req, '_destroy') && !hasOwn(req, '_writableState')) {
    if (!res[kExchange] && res[kSink] == null && res[kCtl] == null &&
        !req[kExchange] && req[kReader] === undefined) {
      const socket = res[kSocket];
      if (socket && socket[kConnection] !== 0 && destroyHttpPair(res, req)) {
        if (res[kChunks]) res[kChunks] = null;
        res[kSocket] = null;
        if (socket[kOwner] === res) {
          socket[kOwner] = null;
          if (socket.timeout !== 0 || socket[kTimer] !== null) socket._clearTimer();
        }
        return;
      }
    }
  }
  if (!res.destroyed) {
    const destroy = res.destroy;
    if (destroy !== writableDestroy || !destroyHttpWritable(res, responseDestroy, releaseResponse)) {
      call0(destroy, res);
    }
  }
  if (req && !req.destroyed) {
    req[kReqFlags] |= R_QUIET;
    const destroy = req.destroy;
    if (destroy !== readableDestroy || !destroyHttpReadable(req, requestDestroy, releaseRequest)) {
      call0(destroy, req);
    }
  }
}

// What the two _destroy() methods do once the exchange has been released.
function releaseRequest(req) {
  return !req[kExchange] && req[kReader] === undefined;
}
function releaseResponse(res) {
  const socket = res[kSocket];
  if (res[kExchange] || res[kSink] != null || res[kCtl] != null || !socket || socket[kConnection] === 0) return false;
  if (res[kChunks]) res[kChunks] = null;
  releaseSocket(res, socket);
  return true;
}

// Returns whether `res` still owned the socket. The next request on the same
// connection may already do.
function releaseSocket(res, socket) {
  res[kSocket] = null;
  if (socket[kOwner] !== res) return false;
  socket[kOwner] = null;
  if (socket.timeout !== 0 || socket[kTimer] !== null) socket._clearTimer();
  return true;
}

function resOnFinish() {
  // A completed response must not expose a socket now serving another request.
  const socket = this[kSocket];
  if (socket && socket[kConnection] && this.socket === socket) this.socket = null;
  nextTick(resFinishNT, this);
}

// Consecutive responses share the text of the current second, as in Node.js.
// A replaced Date is still constructed for every response.
let dateSecond = -1, dateText = '';
function utcDate() {
  const now = coreEvents.originalNow();
  const second = (now - now % 1000) / 1000;
  if (second !== dateSecond) {
    dateText = new Date(now).toUTCString();
    dateSecond = second;
  }
  return dateText;
}

function setDateHeader(res) {
  const has = res.hasHeader;
  if (has === originalHas) {
    const headers = res[kOutHeaders];
    if (headers !== null && headers.date !== undefined) return;
  } else if (ReflectApply(has, res, ['date'])) return;
  const set = res.setHeader;
  // A user-supplied date must still go through normal header validation.
  if (!matches || !matches(coreEvents.global, 'Date', originalDate) ||
      !matches(originalDate.prototype, 'toUTCString', coreEvents.originalUTC)) {
    ReflectApply(set, res, ['Date', new Date().toUTCString()]);
  } else if (set === originalSet && !res._header) {
    headerEntries(res).date = ['Date', utcDate()];
  } else ReflectApply(set, res, ['Date', utcDate()]);
}

function isNullBodyStatus(status) {
  return status === 101 || status === 103 || status === 204 || status === 205 || status === 304;
}

function ServerResponse(req) {
  if (!(this instanceof ServerResponse)) return new ServerResponse(req);
  OutgoingMessage.call(this);
  this.req = req;
  this.statusCode = 200;
  this.statusMessage = undefined;
  this.sendDate = true;
  this._sent100 = false;
  this._expect_continue = false;
  if (req && req.method === 'HEAD') this._hasBody = false;
  if (req && req.socket) this.socket = req.socket;
  this.on('finish', resOnFinish);
}

// The listener accepts its final packet synchronously. Writable can call
// this step directly when the response still uses the built-in _final.
function sendResponse(res) {
  const exchange = res[kExchange];
  if (exchange) {
    if (res[kResFlags] & O_STREAMING) {
      cancelTurnQueueEntry(res);
      let finalBytes = null;
      const tLen = exchange.turnLen;
      const tBuf = exchange.turnBuf;
      if (tBuf !== null && tLen > 0) {
        const out = exchange.output;
        if (out !== null) {
          exchange.output = null;
          if (tLen + out.byteLength <= MAX_COALESCED_BODY) {
            tBuf.set(out, tLen);
            finalBytes = bufSliceView(tBuf, tLen + out.byteLength);
          } else {
            listenerOp(36, exchange, bufSliceView(tBuf, tLen));
            finalBytes = out;
          }
        } else {
          finalBytes = bufSliceView(tBuf, tLen);
        }
      } else if (exchange.output !== null) {
        finalBytes = exchange.output;
        exchange.output = null;
      }
      if (finalBytes !== null) listenerOp(39, exchange, finalBytes);
      else listenerOp(37, exchange, null);
      releaseTurnBuf(exchange);
    } else {
      listenerCall(31, [exchange.ticket, res.statusCode, res._webHeaderList(false)], exchange.output);
    }
    releaseExchange(exchange);
  } else if (res[kResFlags] & O_STREAMING) closeBody(res);
  else res._settle(res._hasBody ? res._takeBody() : null);
}

class _ServerResponseMethods {

  writeHead(statusCode, reason, obj) {
    if (this._header || (this[kResFlags] & O_TURN_BUFFER)) throw ERR_HTTP_HEADERS_SENT('write');
    const originalStatusCode = statusCode;
    statusCode |= 0;
    if (statusCode < 100 || statusCode > 999) {
      throw makeNodeError(RangeError, 'ERR_HTTP_INVALID_STATUS_CODE', 'Invalid status code: ' + originalStatusCode);
    }
    if (typeof reason === 'string') {
      this.statusMessage = reason;
    } else {
      if (!this.statusMessage) this.statusMessage = STATUS_CODES[statusCode] || 'unknown';
      if (obj === undefined || obj === null) obj = reason;
    }
    this.statusCode = statusCode;
    if (obj) {
      if (ArrayIsArray(obj)) {
        if (obj.length && ArrayIsArray(obj[0])) {
          for (let i = 0; i < obj.length; i++) this.appendHeader(obj[i][0], obj[i][1]);
        } else {
          if (obj.length % 2 !== 0) {
            throw makeNodeError(TypeError, 'ERR_INVALID_ARG_VALUE', "The argument 'headers' is invalid. Received " + String(obj));
          }
          for (let i = 0; i < obj.length; i += 2) this.appendHeader(obj[i], obj[i + 1]);
        }
      } else {
        const keys = ObjectKeys(obj);
        for (let i = 0; i < keys.length; i++) {
          const k = keys[i];
          if (k) this.setHeader(k, obj[k]);
        }
      }
    }
    if (isNullBodyStatus(statusCode) || (statusCode >= 100 && statusCode < 200)) this._hasBody = false;
    if (this.sendDate) setDateHeader(this);
    this._header = this._renderHeaders('HTTP/1.1 ' + statusCode + ' ' + this.statusMessage);
    return this;
  }

  _implicitHeader() { this.writeHead(this.statusCode); }

  writeContinue(cb) {
    this._sent100 = true;
    if (typeof cb === 'function') nextTick(cb);
  }
  writeProcessing(cb) {
    if (typeof cb === 'function') nextTick(cb);
  }
  writeEarlyHints(hints, cb) {
    if (typeof cb === 'function') nextTick(cb);
  }

  [kFastByteWrite](chunk) {
    return fastWriteTurnChunk(this, chunk, undefined);
  }

  write(chunk, encoding, callback) {
    if (callback === undefined && typeof encoding !== 'function') {
      const fast = fastWriteTurnChunk(this, chunk, encoding);
      if (fast !== null) return fast;
    }
    const exchange = this[kExchange];
    if (exchange !== undefined && exchange !== null) {
      const flags = this[kResFlags];
      if ((flags & O_TURN_BUFFER) !== 0 || exchange.turnLen > 0) {
        flushTurnExchange(this, exchange);
      } else if (!(flags & (O_STREAMING | O_ENDING)) && !this.destroyed) {
        if (this._header !== null || (flags & (O_HAS_TE | O_COMPLEX_HEADERS)) !== 0 || !startStreamHead(this)) {
          if (!this._header) this._implicitHeader();
          this._startBodyStream();
        }
      }
    } else if (!(this[kResFlags] & (O_STREAMING | O_ENDING)) && this[kSink] != null && !this.destroyed) {
      if (!this._header) this._implicitHeader();
      this._startBodyStream();
    }
    return call3(OutgoingMessage.prototype.write, this, chunk, encoding, callback);
  }

  // Commit headers before waiting for the first write, including for SSE.
  _startBodyStream() {
    const exchange = this[kExchange];
    if (exchange) {
      if (!(this[kResFlags] & O_STREAMING) && !this.destroyed && this._hasBody) {
        this[kResFlags] |= O_STREAMING;
        const head = this._header;
        const msg = this.statusMessage;
        let res;
        if (httpCtl && typeof head === 'string' && head.length <= 16384 &&
            head.endsWith('\r\n\r\n') && head.startsWith('HTTP/1.1 ') &&
            this._webHeaderList === originalWebHeaderList &&
            (typeof msg !== 'string' || (msg.indexOf('\r') === -1 && msg.indexOf('\n') === -1)) &&
            !(this[kOutHeaders] && ArrayIsArray(this[kOutHeaders].cookie && this[kOutHeaders].cookie[1]))) {
          res = httpCtl(50, exchange.ticket, listenEncoder.encode(head));
        } else {
          res = listenerCall(35, [exchange.ticket, this.statusCode, this._webHeaderList(false)], null);
        }
        if (res === -1) this.destroy();
      }
      return;
    }
    const sink = this[kSink];
    if (sink == null || (this[kResFlags] & O_STREAMING) || this.destroyed) return;
    if (!this._hasBody || typeof globalThis.ReadableStream !== 'function') return;
    this[kResFlags] |= O_STREAMING;
    const stream = makeBodyStream(this);
    this._drainBufferedIntoStream();
    this._settle(stream);
  }

  _bodyCanceled() {
    // The consumer of the Web Response went away.
    if (!this.writableFinished && !this.destroyed) this.destroy();
  }

  _write(chunk, encoding, cb) {
    const exchange = this[kExchange];
    if (!exchange) return OutgoingMessage.prototype._write.call(this, chunk, encoding, cb);
    if ((this[kResFlags] & O_TURN_BUFFER) !== 0) {
      commitTurnStreamHead(this, exchange);
      if (this.destroyed) { cb(connResetException('HTTP response rejected')); return; }
    }
    const bytes = toBytes(chunk, encoding);
    const n = bytes.byteLength;
    if (n === 0 || !this._hasBody) { cb(); return; }
    if (this.socket) this.socket.bytesWritten += n;
    // A single end(data) fits in the completion packet in the common case.
    if ((this[kResFlags] & (O_STREAMING | O_ENDING)) === O_ENDING && exchange.turnLen === 0 && n <= listenerChunkSize) {
      exchange.output = bytes;
      cb();
      return;
    }
    if (!(this[kResFlags] & O_STREAMING)) {
      this._startBodyStream();
      if (this.destroyed) { cb(connResetException('HTTP response rejected')); return; }
    }
    if (!exchange.stalled && n <= MAX_COALESCED_BODY) {
      if (exchange.turnLen + n > MAX_COALESCED_BODY) {
        flushTurnExchange(this, exchange);
        if (this.destroyed) { cb(connResetException('HTTP response closed')); return; }
      }
      if (!exchange.stalled) {
        let buf = exchange.turnBuf;
        if (buf === null) buf = exchange.turnBuf = acquireTurnBuf();
        buf.set(bytes, exchange.turnLen);
        exchange.turnLen += n;
        enqueueTurnFlush(this, exchange);
        exchange.onwrite = cb;
        nextTick(completeCoalescedWrite, exchange);
        return;
      }
    }
    if (exchange.turnLen > 0) {
      flushTurnExchange(this, exchange);
      if (this.destroyed) { cb(connResetException('HTTP response closed')); return; }
    }
    if (!exchange.stalled && (this[kResFlags] & O_ENDING) && n <= listenerChunkSize) {
      exchange.output = bytes;
      exchange.onwrite = cb;
      nextTick(completeCoalescedWrite, exchange);
      return;
    }
    exchange.onwrite = cb;
    exchange.output = bytes;
    exchange.offset = 0;
    if (!exchange.stalled) writeListenerChunk(exchange);
  }

  _writev(chunks, cb) {
    const exchange = this[kExchange];
    if (!exchange) {
      if (!this._hasBody) { cb(); return; }
      let total = 0;
      const parts = new Array(chunks.length);
      for (let i = 0; i < chunks.length; i++) {
        const b = toBytes(chunks[i].chunk, chunks[i].encoding);
        parts[i] = b;
        total += b.byteLength;
      }
      if (total === 0) { cb(); return; }
      const combined = parts.length === 1 ? parts[0] : Buffer.concat(parts, total);
      OutgoingMessage.prototype._write.call(this, combined, 'buffer', cb);
      return;
    }
    if ((this[kResFlags] & O_TURN_BUFFER) !== 0) {
      commitTurnStreamHead(this, exchange);
      if (this.destroyed) { cb(connResetException('HTTP response rejected')); return; }
    }
    if (!this._hasBody) { cb(); return; }
    let total = 0;
    const count = chunks.length;
    const parts = chunks.allBuffers ? null : new Array(count);
    for (let i = 0; i < count; i++) {
      const b = parts === null ? chunks[i].chunk : toBytes(chunks[i].chunk, chunks[i].encoding);
      if (parts !== null) parts[i] = b;
      total += b.byteLength;
    }
    if (total === 0) { cb(); return; }
    if (this.socket) this.socket.bytesWritten += total;
    if ((this[kResFlags] & (O_STREAMING | O_ENDING)) === O_ENDING && exchange.turnLen === 0 && total <= listenerChunkSize) {
      const out = new U8(total);
      let off = 0;
      for (let i = 0; i < count; i++) {
        const b = parts === null ? chunks[i].chunk : parts[i];
        if (b.byteLength) { out.set(b, off); off += b.byteLength; }
      }
      exchange.output = out;
      cb();
      return;
    }
    if (!(this[kResFlags] & O_STREAMING)) {
      this._startBodyStream();
      if (this.destroyed) { cb(connResetException('HTTP response rejected')); return; }
    }
    if (!exchange.stalled && total <= MAX_COALESCED_BODY) {
      if (exchange.turnLen + total > MAX_COALESCED_BODY) {
        flushTurnExchange(this, exchange);
        if (this.destroyed) { cb(connResetException('HTTP response closed')); return; }
      }
      if (!exchange.stalled) {
        let buf = exchange.turnBuf;
        if (buf === null) buf = exchange.turnBuf = acquireTurnBuf();
        let off = exchange.turnLen;
        for (let i = 0; i < count; i++) {
          const b = parts === null ? chunks[i].chunk : parts[i];
          if (b.byteLength) { buf.set(b, off); off += b.byteLength; }
        }
        exchange.turnLen = off;
        enqueueTurnFlush(this, exchange);
        exchange.onwrite = cb;
        nextTick(completeCoalescedWrite, exchange);
        return;
      }
    }
    if (exchange.turnLen > 0) {
      flushTurnExchange(this, exchange);
      if (this.destroyed) { cb(connResetException('HTTP response closed')); return; }
    }
    const out = new U8(total);
    let off = 0;
    for (let i = 0; i < count; i++) {
      const b = parts === null ? chunks[i].chunk : parts[i];
      if (b.byteLength) { out.set(b, off); off += b.byteLength; }
    }
    if (!exchange.stalled && (this[kResFlags] & O_ENDING) && total <= listenerChunkSize) {
      exchange.output = out;
      exchange.onwrite = cb;
      nextTick(completeCoalescedWrite, exchange);
      return;
    }
    exchange.onwrite = cb;
    exchange.output = out;
    exchange.offset = 0;
    if (!exchange.stalled) writeListenerChunk(exchange);
  }

  _final(cb) {
    sendResponse(this);
    cb();
  }

  // Builds the Web Response for `body` and settles handleFetch().
  _settle(body) {
    const sink = this[kSink];
    if (sink == null) {
      if (this[kChunks]) this[kChunks] = null;
      return;
    }
    this[kSink] = null;
    const status = this.statusCode;
    let response;
    try {
      response = new globalThis.Response(this._hasBody && !isNullBodyStatus(status) ? body : null, {
        status,
        statusText: this.statusMessage || STATUS_CODES[status] || '',
        headers: this._webHeaderList(false),
      });
    } catch (error) {
      sink.reject(error);
      // A rejected streaming head has no consumer to cancel it or drain writes.
      if (this[kResFlags] & O_STREAMING) nextTick(resFinishNT, this);
      return;
    }
    sink.resolve(response);
  }

  _destroy(err, cb) {
    const exchange = this[kExchange];
    if (exchange) {
      const flags = this[kResFlags];
      cancelTurnQueueEntry(this);
      releaseTurnBuf(exchange);
      if (releaseExchange(exchange)) {
        if (flags & O_STREAMING) {
          listenerOp(38, exchange, null);
        } else if (flags & O_TURN_BUFFER) {
          this[kResFlags] = (flags & ~O_TURN_BUFFER) | O_STREAMING;
          listenerCall(35, [exchange.ticket, exchange.headSnap >> 1, this._webHeaderList(false)], null);
          listenerOp(38, exchange, null);
        } else {
          listenerCall(31, [exchange.ticket, 500, []], null);
        }
      }
      const failure = err || connResetException('aborted');
      if (!exchange.req.destroyed) exchange.req.destroy(failure);
      if (exchange.onwrite) {
        const writeCb = exchange.onwrite;
        exchange.onwrite = null;
        writeCb(failure);
      }
    }
    const sink = this[kSink];
    if (sink != null) {
      this[kSink] = null;
      sink.reject(err || connResetException('The response was destroyed before it was sent'));
    }
    closeBody(this, err || undefined);
    if (this[kChunks]) this[kChunks] = null;
    // Use the original socket even if the handler detached or replaced
    // res.socket. The host owns the underlying TCP connection.
    const socket = this[kSocket];
    const owner = socket ? releaseSocket(this, socket) : false;
    cb(err);
    // A complete reply leaves its connection open for the next request.
    if (socket && (socket[kConnection] === 0 || (exchange && owner))) socket._close(!!err);
  }
}
__es.node_core.streams.registerHttpFinal(_ServerResponseMethods.prototype._final, sendResponse);
inheritMethods(ServerResponse, OutgoingMessage, _ServerResponseMethods);

const ServerResponseProto = ServerResponse.prototype;
const writeResponse = ServerResponseProto._write;
const responseDestroy = ServerResponseProto._destroy;
const bufferFrom = Buffer.from;
const hasOwn = Object.hasOwn;
const getPrototypeOf = Object.getPrototypeOf;
const lookupSetter = Object.prototype.__lookupSetter__;

function endListenerString(res, chunk) {
  // At most three UTF-8 bytes per UTF-16 code unit. Larger strings go
  // through _write so encoding is still paid only once, even at the limit.
  if (chunk.length * 3 > listenerChunkSize || (res[kResFlags] & (O_STREAMING | O_TURN_BUFFER))) return false;
  const exchange = res[kExchange];
  // A user-provided getter must run exactly once, with writableLength set.
  // Keep the original prototype and check for accessors before reading it.
  if (!exchange || Writable.prototype.end !== writableEnd ||
      Buffer.from !== bufferFrom || hasOwn(res, '_write') ||
      getPrototypeOf(res) !== ServerResponse.prototype ||
      lookupGetter.call(ServerResponse.prototype, '_write') || res._write !== writeResponse) return false;
  const state = res._writableState;
  if (!state || hasOwn(state, 'onwrite') || !canEndInOnePacket(state)) return false;

  // Skip the temporary Buffer view and the synchronous _write -> onwrite
  // round trip. Leave _final, prefinish, callbacks and finish to Writable.
  if (chunk.length && res._hasBody) {
    const socket = res[kSocket];
    if (!socket || socket.destroyed || lookupGetter.call(res, 'socket') || socket !== res.socket ||
        lookupGetter.call(socket, 'bytesWritten') || lookupSetter.call(socket, 'bytesWritten')) return false;
    const bytes = listenEncoder.encode(chunk);
    socket.bytesWritten += bytes.byteLength;
    exchange.output = bytes;
  }
  state.writecb = null;
  state.sync = false;
  return true;
}

// The usual reply, a string for an untouched response, does not need the
// general path at all: __es.node_http_end checks every hook that path would
// call, then writes its final state and sends the packet. It has no effect
// unless it returns 1 (src/ecmascript/node_http_end.rs).
const endPacket = __es.node_http_end;
let endPlan = null, endWait = 0, endRetry = 1;

function endInOneStep(res, chunk) {
  if (endPlan === null && !prepareEnd()) return false;
  let result = endPacket(endPlan, res, chunk);
  // At most a missing header table and then a new second.
  for (let i = 0; i < 2 && (result === 3 || result === 4); i++) {
    if (result === 4) headerEntries(res);
    else {
      const text = utcDate();
      __es.node_http_date(endPlan, dateSecond * 1000, text);
    }
    result = endPacket(endPlan, res, chunk);
  }
  if (result === 2) endPlan = null;
  return result === 1;
}

// Streaming header commit in Wasm (flushHeaders / first streaming write):
// formats HTTP/1.1 head, commits Date / _header / statusMessage / O_STREAMING,
// and dispatches op 50 without JS _implicitHeader / _renderHeaders / TextEncoder.
function startStreamHead(res) {
  if (endPlan === null && !prepareEnd()) return false;
  let result = endPacket(endPlan, res, true);
  for (let i = 0; i < 2 && (result === 3 || result === 4); i++) {
    if (result === 4) headerEntries(res);
    else {
      const text = utcDate();
      __es.node_http_date(endPlan, dateSecond * 1000, text);
    }
    result = endPacket(endPlan, res, true);
  }
  if (result === 2) { endPlan = null; return false; }
  if (result === 5) { res.destroy(); return true; }
  return result === 1;
}

// Names the general path looks up on the response, each on its first holder.
const endHooks = ['writableEnded', 'destroyed', 'destroy', '_destroy', '_implicitHeader', 'writeHead',
  'hasHeader', 'setHeader', '_renderHeaders', '_webHeaderList', '_startBodyStream', '_write', '_final', 'emit'];
const reqTeardownHooks = ['destroyed', 'destroy', '_destroy', 'emit'];

// Snapshot the hooks while the complete guards prove that they are the
// original ones. Wait for twice as many replies after every attempt, so an
// application that keeps replacing a hook does not pay for a plan each time.
function prepareEnd() {
  if (endPacket === undefined || !listenEncoder || ++endWait < endRetry) return false;
  endWait = 0;
  if (endRetry < 1024) endRetry *= 2;
  const Encoder = coreEvents.originalEncoder;
  if (!(simpleHooks() || renewHttpHooks()) || !matches(Buffer, 'from', bufferFrom) ||
      !Encoder || !guard([listenEncoder]) || getPrototypeOf(listenEncoder) !== Encoder.prototype ||
      hasOwn(listenEncoder, 'encode') || !matches(Encoder.prototype, 'encode', coreEvents.originalEncode) ||
      !matches(coreEvents.originalJSON, 'stringify', coreEvents.originalStringify) ||
      !matches(originalDate.prototype, 'toUTCString', coreEvents.originalUTC)) return false;
  const pins = [];
  const found = { __proto__: null };
  for (let holder = ServerResponse.prototype; holder !== Object.prototype; holder = getPrototypeOf(holder)) {
    pins.push(holder);
    for (let i = 0; i < endHooks.length; i++) {
      if (!found[endHooks[i]] && hasOwn(holder, endHooks[i])) {
        found[endHooks[i]] = true;
        pins.push(endHooks[i]);
      }
    }
    // OutgoingMessage.prototype.end calls this one directly.
    if (holder === Writable.prototype) pins.push('end');
  }
  const reqFound = { __proto__: null };
  for (let holder = IncomingMessage.prototype; holder !== originalStreams.Stream.prototype; holder = getPrototypeOf(holder)) {
    pins.push(holder);
    for (let i = 0; i < reqTeardownHooks.length; i++) {
      if (!reqFound[reqTeardownHooks[i]] && hasOwn(holder, reqTeardownHooks[i])) {
        reqFound[reqTeardownHooks[i]] = true;
        pins.push(reqTeardownHooks[i]);
      }
    }
  }
  const states = originalStreams.WritableState.prototype;
  const rStates = originalStreams.ReadableState.prototype;
  pins.push(states, 'sync', 'writecb', 'onwrite', rStates,
    Buffer, 'from', Buffer.prototype, U8.prototype, TypedArrayProto);
  for (const taProp of ['byteLength', 'byteOffset', 'buffer']) {
    if (hasOwn(TypedArrayProto, taProp)) pins.push(taProp);
  }
  pins.push(originalDate.prototype, 'toUTCString',
    Function.prototype, 'call', listenEncoder, Encoder.prototype, 'encode', coreEvents.originalJSON, 'stringify');
  endPlan = __es.node_http_plan([
    pins,
    ['_header', '_hasBody', 'sendDate', 'statusCode', 'statusMessage', 'socket', '_events', '_writableState', 'req'],
    [...endHooks, '_readableState'],
    ['length', 'pendingcb'], ['sync', 'writecb', 'onwrite'],
    ['destroyed', 'bytesWritten', 'timeout'], [],
    ['ticket'],
    ['HTTP/1.1 ', ServerResponse.prototype, states, originalStreams.W_HTTP_INITIAL, originalStreams.W_HTTP_SENT,
      STATUS_CODES, '200', 'date', 'Date', coreEvents.global, originalDate, statusOK, 'prefinish',
      'JSON', coreEvents.originalJSON, O_ENDING, 1, O_STREAMING, Buffer.prototype, null,
      IncomingMessage.prototype, rStates, W_HTTP_DESTROY_MASK, kHttpConstructed,
      S_DESTROYED_CONSTRUCTED, S_DESTROYED_CLOSED],
    [kOutHeaders, kResFlags, kSocket, kExchange, originalStreams.kWritableState, kOwner, kTimer, kConnection, kReader],
    ['_readableState'],
    [...reqTeardownHooks, '_writableState'],
  ]) || null;
  return endPlan !== null;
}

// ---------------------------------------------------------------------------
// Server.
const kAddress = Symbol('kAddress');
const kIncomingMessage = Symbol('kIncomingMessage');
const kServerResponse = Symbol('kServerResponse');

// Node upgrade handlers (including ws) write their own switching-protocols
// response to the socket, sometimes split across writes or followed by a
// frame in the same write. Hyper needs just the HTTP head to transfer the
// connection. After that, only opaque bytes cross this bridge.
const kUpgrade = Symbol('kUpgrade');

function upgradeHead(state, chunk) {
  const prev = state.head.length;
  const text = state.head + chunk.toString('latin1', 0, maxHeaderSize - prev);
  const end = text.indexOf('\r\n\r\n', Math.max(0, prev - 3));
  if (end < 0) {
    if (text.length >= maxHeaderSize) {
      throw makeNodeError(Error, 'HPE_HEADER_OVERFLOW', 'Upgrade response headers too large');
    }
    state.head = text;
    return chunk.length;
  }
  const lines = text.slice(0, end).split('\r\n');
  const statusLine = lines[0];
  const status = Number(statusLine.slice(9, 12));
  if ((!statusLine.startsWith('HTTP/1.1 ') && !statusLine.startsWith('HTTP/1.0 ')) ||
      !NumberIsInteger(status) || (status !== 101 && (status < 200 || status > 599)) ||
      (statusLine.length > 12 && statusLine[12] !== ' ')) {
    throw makeNodeError(Error, 'HPE_INVALID_STATUS', 'Invalid upgrade response status');
  }
  const fields = [];
  for (let i = 1; i < lines.length; i++) {
    const line = lines[i];
    const sep = line.indexOf(':');
    if (sep <= 0) throw ERR_INVALID_HTTP_TOKEN('Header name', line);
    const name = asciiLower(line.slice(0, sep));
    const value = line.slice(sep + 1).trim();
    validateHeaderName(name);
    validateHeaderValue(name, value);
    fields.push([name, value]);
  }
  // Non-101 responses (e.g. authentication failures) keep normal HTTP
  // framing, including support for separate writes of the error body.
  if (listenerCall(status === 101 ? 40 : 35, [state.ticket, status, fields], null) === -1) {
    throw connResetException('Upgrade response rejected');
  }
  state.head = null;
  state.accepted = status === 101;
  if (state.accepted) state.socket._read();
  return end + 4 - prev;
}

function upgradeWrite(state) {
  while (state.chunk) {
    const chunk = state.chunk;
    const start = state.offset;
    const end = Math.min(start + listenerChunkSize, chunk.length);
    const part = start === 0 && end === chunk.length ? chunk : chunk.subarray(start, end);
    const res = listenerOp(state.accepted ? 41 : 36, state, part);
    if (res === -1) {
      const done = state.done;
      state.done = null;
      state.chunk = null;
      done(connResetException('Upgrade socket write failed'));
      return;
    }
    if (res === 2) return;
    state.offset = end;
    if (end === chunk.length) state.chunk = null;
    if (res !== 1) return;
  }
  const done = state.done;
  state.done = null;
  done();
}

class UpgradeSocket extends Duplex {
  constructor(server, pending, ticket, parsed) {
    super({ allowHalfOpen: false });
    this.server = server;
    this.connecting = false;
    this.pending = false;
    this.remoteAddress = parsed[3];
    this.remotePort = parsed[4];
    this.remoteFamily = this.remoteAddress.includes(':') ? 'IPv6' : 'IPv4';
    this.localAddress = server[kAddress].address;
    this.localPort = server[kAddress].port;
    if (parsed[7]) setInboundTls(this, parsed[7]);
    this.bytesRead = 0;
    this.bytesWritten = 0;
    this.timeout = 0;
    this[kTimer] = null;
    const state = {
      upgrade: true, socket: this, pending, ticket,
      head: '', accepted: false, reading: false, ended: false, chunk: null, offset: 0, done: null,
    };
    this[kUpgrade] = state;
    pending.set(ticket, state);
  }
  get bufferSize() { return this.writableLength; }
  get readyState() {
    if (!this.readable) return this.writable ? 'writeOnly' : 'closed';
    return this.writable ? 'open' : 'readOnly';
  }
  address() {
    return { address: this.localAddress, family: this.localAddress.includes(':') ? 'IPv6' : 'IPv4', port: this.localPort };
  }
  _read() {
    const state = this[kUpgrade];
    if (!state || !state.accepted || state.reading || state.ended) return;
    state.reading = true;
    if (listenerOp(42, state, null) === -1) this.destroy();
  }
  _write(chunk, encoding, done) {
    const state = this[kUpgrade];
    const bytes = asBuffer(toBytes(chunk, encoding));
    this.bytesWritten += bytes.length;
    this._touch();
    let offset = 0;
    if (state.head !== null) {
      try { offset = upgradeHead(state, bytes); }
      catch (error) { done(error); return; }
    }
    if (offset === bytes.length || this.destroyed) { done(); return; }
    // Keep one write outstanding. Writable manages corking, high-water
    // marks and drain. Each acknowledgement releases up to 64 KiB.
    state.offset = offset;
    state.chunk = bytes;
    state.done = done;
    upgradeWrite(state);
  }
  _final(done) {
    const state = this[kUpgrade];
    // A handler may reject the upgrade simply by closing the connection.
    if (state.head === '') {
      done();
      this.destroy();
      return;
    }
    if (state.head !== null) {
      done(makeNodeError(Error, 'HPE_INVALID_EOF_STATE', 'Incomplete upgrade response'));
      return;
    }
    state.ended = true;
    if (listenerOp(state.accepted ? 43 : 37, state, null) === -1) {
      done(connResetException('Upgrade socket closed'));
      return;
    }
    done();
    if (!state.accepted) this.destroy();
  }
  _destroy(err, cb) {
    const state = this[kUpgrade];
    this[kUpgrade] = null;
    this._clearTimer();
    if (state.pending.delete(state.ticket) && !state.ended) {
      listenerOp(state.head === null && !state.accepted ? 38 : 44, state, null);
    }
    if (state.done) state.done(err || connResetException('Upgrade socket closed'));
    cb(err);
  }
}
for (const name of ['setTimeout', '_arm', '_touch', '_clearTimer', 'setKeepAlive', 'setNoDelay', 'ref', 'unref', 'getProtocol', 'getCipher', 'getPeerCertificate']) {
  UpgradeSocket.prototype[name] = Socket.prototype[name];
}

function dispatchUpgrade(server, pending, ticket, parsed, body) {
  if (server.listenerCount('upgrade') === 0) {
    listenerCall(31, [ticket, 400, []], null);
    return;
  }
  const socket = new UpgradeSocket(server, pending, ticket, parsed);
  try {
    const req = listenerRequest(server, socket, parsed);
    req.upgrade = true;
    req.complete = true;
    req.push(null);
    server.emit('connection', socket);
    // Hyper delivers read-ahead bytes with the first socket read.
    if (!socket.destroyed) server.emit('upgrade', req, socket, body ? asBuffer(body) : Buffer.alloc(0));
  } catch (error) {
    socket.destroy();
    console.error(error);
  }
}

function cancelUpgrade(state) {
  const socket = state.socket;
  socket.destroy(socket.listenerCount('error') ? connResetException('Upgrade canceled') : null);
}

function dispatchUpgradeEvent(state, event, body) {
  const socket = state.socket;
  socket._touch();
  if (event === 'upgrade-data') {
    state.reading = false;
    socket.bytesRead += body.byteLength;
    socket.push(asBuffer(body));
  } else if (event === 'upgrade-drain' || event === 'drain') {
    if (state.done) upgradeWrite(state);
  } else if (event === 'upgrade-end') {
    socket.push(null);
    if (!socket.writableEnded && !socket.destroyed) socket.end();
  } else if (event === 'upgrade-close') {
    state.pending.delete(state.ticket);
    socket.destroy();
  }
}

// pathname + search of an absolute URL string, without parsing it.
function requestTarget(url) {
  const n = url.length;
  let i = url.indexOf('://');
  if (i === -1) return url.charCodeAt(0) === 47 ? url : '/';
  i += 3;
  while (i < n) {
    const c = url.charCodeAt(i);
    if (c === 47 || c === 63 || c === 35) break;
    i++;
  }
  let end = url.indexOf('#', i);
  if (end === -1) end = n;
  if (i >= end) return '/';
  return url.charCodeAt(i) === 47 ? url.slice(i, end) : '/' + url.slice(i, end);
}

// authority (host[:port]) of an absolute URL string, without parsing it.
function requestHost(url) {
  const i = url.indexOf('://');
  if (i === -1) return '';
  const start = i + 3;
  let end = url.indexOf('/', start);
  const q = url.indexOf('?', start);
  const h = url.indexOf('#', start);
  if (q !== -1 && (end === -1 || q < end)) end = q;
  if (h !== -1 && (end === -1 || h < end)) end = h;
  const auth = end === -1 ? url.slice(start) : url.slice(start, end);
  const at = auth.lastIndexOf('@');
  return at === -1 ? auth : auth.slice(at + 1);
}

// Listener metadata travels separately from the raw request/response bytes.
// The host issues per-store request tickets and owns HTTP/1 framing.
const kListener = Symbol('kListener');
const kRef = Symbol('kRef');
const startListener = typeof __es.node_tcp_start === 'function' ? __es.node_tcp_start : null;
const controlListener = typeof __es.node_fs_call === 'function' ? __es.node_fs_call : null;
const httpCtl = typeof __es.node_http_ctl === 'function' ? __es.node_http_ctl : null;
let listenEncoder, listenDecoder;
function listenerCall(op, metadata, body) {
  return controlListener(op, listenEncoder.encode(JSON.stringify(metadata)), body);
}

// Per-exchange bounded 32 KiB same-turn response coalescing with a bounded
// 4-slab worker pool (<= 128 KiB max idle retained capacity). Same-turn
// res.write(...) + res.end(...) collapses into a single un-chunked op 48
// Content-Length response (Case A); multi-turn async streaming, >= 32 KiB
// bursts, or explicit flushHeaders() flush in one batched op 36 crossing at
// turn quiescence via $fs_node_immediate_or_flush (Case B).
const MAX_COALESCED_BODY = 32 * 1024;
const TURN_POOL_MAX = 4;
const turnBufPool = [];
const turnFlushQueue = [];
let turnFlushActiveCount = 0;
let turnFlushArmed = false;

function acquireTurnBuf() {
  return turnBufPool.length > 0 ? turnBufPool.pop() : new U8(MAX_COALESCED_BODY);
}

function releaseTurnBuf(exchange) {
  const buf = exchange.turnBuf;
  if (buf !== null) {
    exchange.turnBuf = null;
    exchange.turnLen = 0;
    if (buf.byteLength === MAX_COALESCED_BODY && turnBufPool.length < TURN_POOL_MAX) {
      turnBufPool.push(buf);
    }
  } else {
    exchange.turnLen = 0;
  }
}

function decTurnFlushActive() {
  if (--turnFlushActiveCount <= 0) {
    turnFlushActiveCount = 0;
    turnFlushQueue.length = 0;
    if (turnFlushArmed) {
      turnFlushArmed = false;
      if (armHttpTurnFlush !== undefined) armHttpTurnFlush(undefined, undefined, false);
    }
  }
}

function cancelTurnQueueEntry(res) {
  const flags = res[kResFlags];
  if ((flags & O_IN_TURN_QUEUE) !== 0) {
    res[kResFlags] = flags & ~O_IN_TURN_QUEUE;
    decTurnFlushActive();
  }
}

function enqueueTurnFlush(res, exchange) {
  if ((res[kResFlags] & O_IN_TURN_QUEUE) === 0) {
    res[kResFlags] |= O_IN_TURN_QUEUE;
    turnFlushQueue.push(exchange);
    turnFlushActiveCount++;
    if (!turnFlushArmed) {
      turnFlushArmed = true;
      if (armHttpTurnFlush !== undefined) {
        armHttpTurnFlush(undefined, flushTurnQueue, true);
      } else if (microtaskQueue !== null) {
        microtaskQueue(flushTurnQueue);
      }
    }
  }
}

function flushTurnQueue() {
  turnFlushArmed = false;
  const len = turnFlushQueue.length;
  if (len === 0) {
    turnFlushActiveCount = 0;
    return;
  }
  const items = turnFlushQueue.splice(0, len);
  turnFlushActiveCount = 0;
  for (let i = 0; i < items.length; i++) {
    const ex = items[i];
    const res = ex.res;
    if ((res[kResFlags] & O_IN_TURN_QUEUE) !== 0) {
      res[kResFlags] &= ~O_IN_TURN_QUEUE;
      if (res[kExchange] === ex && !res.destroyed) {
        flushTurnExchange(res, ex);
      } else {
        releaseTurnBuf(ex);
      }
    }
  }
}

function commitTurnStreamHead(res, exchange) {
  let flags = res[kResFlags];
  if ((flags & O_TURN_BUFFER) !== 0) {
    flags &= ~O_TURN_BUFFER;
    res[kResFlags] = flags;
    const snap = exchange.headSnap;
    const wantStatus = snap >> 1;
    const wantDate = (snap & 1) !== 0;
    const curStatus = res.statusCode, curMsg = res.statusMessage, curDate = res.sendDate;
    const mutated = curStatus !== wantStatus || curDate !== wantDate || curMsg !== undefined;
    if (mutated) {
      res.statusCode = wantStatus;
      res.statusMessage = undefined;
      res.sendDate = wantDate;
    }
    const state = res._writableState;
    const sflags = state ? state[kWritableState] : 0;
    const restoreSync = state && sflags === (W_HTTP_INITIAL & ~W_HTTP_SYNC);
    if (restoreSync) state[kWritableState] = W_HTTP_INITIAL;
    if ((flags & (O_STREAMING | O_HAS_TE | O_COMPLEX_HEADERS)) !== 0 || res._header !== null || !startStreamHead(res)) {
      if (restoreSync) state[kWritableState] = sflags;
      if (!res._header) res._implicitHeader();
      res._startBodyStream();
    } else if (restoreSync) {
      state[kWritableState] = sflags;
    }
    if (mutated) {
      res.statusCode = curStatus;
      if (curMsg !== undefined) res.statusMessage = curMsg;
      res.sendDate = curDate;
    }
  } else if ((flags & O_STREAMING) === 0 && !res.destroyed) {
    if ((flags & (O_HAS_TE | O_COMPLEX_HEADERS)) !== 0 || res._header !== null || !startStreamHead(res)) {
      if (!res._header) res._implicitHeader();
      res._startBodyStream();
    }
  }
}

function flushTurnExchange(res, exchange) {
  cancelTurnQueueEntry(res);
  if ((res[kResFlags] & O_STREAMING) === 0) {
    commitTurnStreamHead(res, exchange);
    if (res.destroyed) {
      releaseTurnBuf(exchange);
      return;
    }
  }
  const len = exchange.turnLen;
  const buf = exchange.turnBuf;
  if (buf === null || len === 0) {
    releaseTurnBuf(exchange);
    return;
  }
  const slice = bufSliceView(buf, len);
  const rc = listenerOp(36, exchange, slice);
  if (rc === 2) {
    exchange.stalled = true;
    exchange.output = buf.slice(0, len);
    exchange.offset = 0;
    releaseTurnBuf(exchange);
  } else {
    releaseTurnBuf(exchange);
    if (rc === -1) res.destroy();
    else if (rc === 0) exchange.stalled = true;
  }
}

function fastWriteTurnChunk(res, chunk, encoding) {
  const exchange = res[kExchange];
  if (exchange === undefined || exchange === null || exchange.stalled) return null;
  let flags = res[kResFlags];
  if ((flags & O_ENDING) !== 0) return null;
  if (!intact || !intact(httpHooks.token) || !intact(streamHooks.token) ||
      getPrototypeOf(res) !== ServerResponseProto || hasOwn(res, '_write') || hasOwn(res, 'destroyed')) {
    return null;
  }
  const state = res._writableState;
  if (!state || hasOwn(state, 'onwrite')) return null;
  const sflags = state[kWritableState];
  if ((sflags & W_HTTP_FAST_MASK) !== kHttpConstructed || state.length !== 0) return null;
  if (!res._hasBody) return null;
  const sock = res.socket;
  if (sock !== null && (sock !== res[kSocket] || sock.destroyed)) return null;

  let isBytes = false;
  let n = 0;
  if (typeof chunk === 'string') {
    if ((encoding !== undefined && encoding !== 'utf8' && encoding !== 'utf-8') ||
        (sflags & W_DEFAULT_UTF8_ENCODING) === 0 ||
        nativeUtf8ByteLength === null || nativeBufUtf8Write === null) {
      return null;
    }
    if (chunk.length > 0) {
      n = nativeUtf8ByteLength(chunk);
      if (n < 0) return null;
    }
  } else if ((encoding === undefined || encoding === 'buffer') &&
             (nativeIsUint8Array !== null ? nativeIsUint8Array(chunk) : chunk instanceof U8)) {
    isBytes = true;
    n = chunk.byteLength;
  } else {
    return null;
  }

  if ((flags & (O_STREAMING | O_TURN_BUFFER)) === 0) {
    const status = res.statusCode;
    if (typeof status !== 'number' || (status | 0) !== status ||
        status < 200 || status > 599 || status === 204 || status === 205 || status === 304) {
      return null;
    }
    const ev = res._events;
    if (res._header === null && (flags & (O_HAS_TE | O_COMPLEX_HEADERS)) === 0 &&
        res.statusMessage === undefined && (res.sendDate === true || res.sendDate === false) &&
        res.emit === eventEmit && (ev === undefined || ev.prefinish === undefined) &&
        matches(res, 'statusCode', status)) {
      flags |= O_TURN_BUFFER;
      res[kResFlags] = flags;
      exchange.headSnap = (status << 1) | (res.sendDate ? 1 : 0);
    } else {
      if (res._header !== null || (flags & (O_HAS_TE | O_COMPLEX_HEADERS)) !== 0 || !startStreamHead(res)) {
        if (!res._header) res._implicitHeader();
        res._startBodyStream();
      }
      if (res.destroyed) return false;
      flags = res[kResFlags];
      if ((flags & O_STREAMING) === 0) return null;
    }
  }

  if ((sflags & W_HTTP_SYNC) !== 0) state[kWritableState] = sflags & ~W_HTTP_SYNC;
  if (n === 0) {
    if ((flags & O_TURN_BUFFER) !== 0) enqueueTurnFlush(res, exchange);
    return true;
  }

  const curLen = exchange.turnLen;
  if (curLen + n <= MAX_COALESCED_BODY) {
    if (sock !== null) sock.bytesWritten += n;
    let buf = exchange.turnBuf;
    if (buf === null) buf = exchange.turnBuf = acquireTurnBuf();
    if (isBytes) buf.set(chunk, curLen);
    else nativeBufUtf8Write(buf, chunk, curLen, n);
    exchange.turnLen = curLen + n;
    enqueueTurnFlush(res, exchange);
    return true;
  }

  flushTurnExchange(res, exchange);
  if (res.destroyed) return false;
  if (exchange.stalled || n > MAX_COALESCED_BODY) return null;

  if (sock !== null) sock.bytesWritten += n;
  const buf = exchange.turnBuf = acquireTurnBuf();
  if (isBytes) buf.set(chunk, 0);
  else nativeBufUtf8Write(buf, chunk, 0, n);
  exchange.turnLen = n;
  enqueueTurnFlush(res, exchange);
  return true;
}

function tryCollapseTurnEnd(res, exchange, chunk, encoding, callback) {
  if (typeof chunk === 'function') { callback = chunk; chunk = null; encoding = undefined; }
  else if (typeof encoding === 'function') { callback = encoding; encoding = undefined; }
  if (res._header !== null || (res[kResFlags] & (O_STREAMING | O_ENDING | O_HAS_TE | O_COMPLEX_HEADERS)) !== 0) {
    return false;
  }
  const ev = res._events;
  if (ev !== undefined && ev.prefinish !== undefined) return false;
  let finalLen = 0;
  let finalIsBytes = false;
  if (chunk !== null && chunk !== undefined) {
    if (typeof chunk === 'string') {
      if (encoding !== undefined && encoding !== 'utf8' && encoding !== 'utf-8') return false;
      if (nativeUtf8ByteLength === null || nativeBufUtf8Write === null) return false;
      if (chunk.length > 0) {
        finalLen = nativeUtf8ByteLength(chunk);
        if (finalLen < 0) return false;
      }
    } else if ((encoding === undefined || encoding === 'buffer') &&
               (nativeIsUint8Array !== null ? nativeIsUint8Array(chunk) : chunk instanceof U8)) {
      finalIsBytes = true;
      finalLen = chunk.byteLength;
    } else {
      return false;
    }
  }
  const prevLen = exchange.turnLen;
  const totalLen = prevLen + finalLen;
  if (totalLen > MAX_COALESCED_BODY) return false;

  let bodyArg = '';
  if (totalLen > 0) {
    let buf = exchange.turnBuf;
    if (buf === null) buf = exchange.turnBuf = acquireTurnBuf();
    if (finalLen > 0) {
      if (finalIsBytes) buf.set(chunk, prevLen);
      else nativeBufUtf8Write(buf, chunk, prevLen, finalLen);
    }
    bodyArg = bufSliceView(buf, totalLen);
  }

  const snap = exchange.headSnap;
  const wantStatus = snap >> 1;
  const wantDate = (snap & 1) !== 0;
  const curStatus = res.statusCode, curMsg = res.statusMessage, curDate = res.sendDate;
  const mutated = curStatus !== wantStatus || curDate !== wantDate || curMsg !== undefined;
  if (mutated) {
    res.statusCode = wantStatus;
    res.statusMessage = undefined;
    res.sendDate = wantDate;
  }

  const sock = res.socket;
  const adjustSock = sock !== null && sock === res[kSocket] && prevLen > 0;
  if (adjustSock) sock.bytesWritten -= prevLen;
  const savedFlags = res[kResFlags];
  res[kResFlags] = 0;
  const state = res._writableState;
  const sflags = state ? state[kWritableState] : 0;
  const restoreSync = state && sflags === (W_HTTP_INITIAL & ~W_HTTP_SYNC);
  if (restoreSync) state[kWritableState] = W_HTTP_INITIAL;

  const ok = endInOneStep(res, bodyArg);
  if (!ok) {
    if (restoreSync) state[kWritableState] = sflags;
    if (mutated) {
      res.statusCode = curStatus;
      res.statusMessage = curMsg;
      res.sendDate = curDate;
    }
    res[kResFlags] = savedFlags;
    if (adjustSock) sock.bytesWritten += prevLen;
    return false;
  }
  if (mutated) {
    res.statusCode = curStatus;
    if (curMsg !== undefined) res.statusMessage = curMsg;
    res.sendDate = curDate;
  }
  if ((savedFlags & O_IN_TURN_QUEUE) !== 0) decTurnFlushActive();
  releaseTurnBuf(exchange);
  releaseExchange(exchange);
  if (callback === undefined) nextTick(httpPacketFinishNT, res);
  else finishHttpPacket(res, callback);
  return true;
}

function completeCoalescedWrite(exchange) {
  const cb = exchange.onwrite;
  if (!cb) return;
  exchange.onwrite = null;
  try {
    cb();
  } catch (error) {
    if (exchange.res && !exchange.res.destroyed) exchange.res.destroy();
    console.error(error);
  }
}

// Keep at most 64 KiB in flight on the host stream window. The Writable queue
// owns later writes once the host window signals backpressure (return 0 or 2).
const listenerChunkSize = 64 * 1024;
function listenerOp(op, exchange, bytes) {
  if (httpCtl && (op === 34 || op === 36 || op === 37 || op === 38 || op === 39)) {
    return httpCtl(op, exchange.ticket, bytes);
  }
  let meta = exchange.idBytes;
  if (!meta) meta = exchange.idBytes = listenEncoder.encode(String(exchange.ticket));
  return controlListener(op, meta, bytes);
}

function listenerData(req, bytes) {
  if (req[kReqFlags]) req[kReqFlags] &= ~R_PULLING;
  if (req.destroyed) return;
  if (req.socket) {
    req.socket.bytesRead += bytes.byteLength;
    req.socket._touch();
  }
  // Readable will call _read again when it has room, including after pause().
  req.push(asBuffer(bytes));
}

function writeListenerChunk(exchange) {
  while (exchange.output !== null) {
    const bytes = exchange.output;
    const start = exchange.offset;
    const size = Math.min(bytes.byteLength - start, listenerChunkSize);
    const chunk = start === 0 && size === bytes.byteLength ? bytes :
      new U8(bytes.buffer, bytes.byteOffset + start, size);
    const res = listenerOp(36, exchange, chunk);
    if (res === -1) {
      exchange.output = null;
      exchange.res.destroy();
      return;
    }
    if (res === 2) {
      exchange.stalled = true;
      return;
    }
    exchange.offset += size;
    // The host has copied this slice. Do not pin its entire backing buffer
    // while waiting for the last acknowledgment from a slow client.
    if (exchange.offset === bytes.byteLength) exchange.output = null;
    if (res === 0) {
      exchange.stalled = true;
      return;
    }
  }
  const cb = exchange.onwrite;
  exchange.onwrite = null;
  if (cb) cb();
}

function releaseExchange(exchange) {
  const res = exchange.res;
  cancelTurnQueueEntry(res);
  releaseTurnBuf(exchange);
  const active = res[kExchange] === exchange;
  exchange.req[kExchange] = null;
  res[kExchange] = null;
  exchange.first = exchange.output = null;
  const pending = exchange.pending;
  if (pending.size !== 0 || pending.delete !== originalMapDelete) {
    pending.delete(exchange.ticket);
  }
  return active;
}

// The host sends -ticket when it stops waiting for a response. Remove the
// registration before running user code, including any 'aborted' listeners.
function cancelListenerRequest(pending, ticket) {
  const exchange = pending.get(ticket);
  if (!exchange) return;
  pending.delete(ticket);
  if (exchange.upgrade) cancelUpgrade(exchange);
  else exchange.res.destroy();
}

// The TCP connection has ended, whichever side closed it. This can arrive
// before the cancellation of a request that was still in progress.
function connectionEnded(id) {
  const socket = connections.get(id);
  if (socket === undefined) return;
  connections.delete(id);
  const res = socket[kOwner];
  if (res !== null && res[kExchange]) res.destroy();
  socket._close(false);
}

function listenerRequest(server, socket, parsed) {
  // Hyper supplies lowercase header names. The origin-form packet carries
  // the exact rawHeaders array, while older hosts send absolute URLs and
  // nested pairs. A custom constructor still receives only its socket.
  const flat = parsed[1].charCodeAt(0) === 47;
  const headers = parsed[2];
  const Incoming = server[kIncomingMessage];
  const adopt = flat && Incoming === IncomingMessage;
  const req = adopt ? new IncomingMessage(socket, kListenerHeaders, headers) : new Incoming(socket);
  setHttp11(req);
  req.method = parsed[0];
  req.url = flat ? parsed[1] : requestTarget(parsed[1]);
  req.joinDuplicateHeaders = server.joinDuplicateHeaders;
  if (flat) {
    // Preserve eager population for an already-observed or replaced map
    // (e.g. a subclass that initialized its own headers). The normal
    // constructor can keep the original raw array even on hook fallback.
    if (adopt && req[kHeaders] == null && lookupGetter.call(req, 'headers') === getIncomingHeaders) {
      req[kHeadersCount] = headers.length;
      return req;
    }
    for (let i = 0; i < headers.length; i += 2) {
      const key = headers[i], value = headers[i + 1];
      if (!adopt) req.rawHeaders.push(key, value);
      addLowerHeaderLine(key, value, req.headers, req.joinDuplicateHeaders);
    }
  } else {
    for (let i = 0; i < headers.length; i++) {
      const pair = headers[i];
      req.rawHeaders.push(pair[0], pair[1]);
      addHeaderLine(pair[0], pair[1], req.headers, req.joinDuplicateHeaders);
    }
  }
  if (req.headers.host === undefined) {
    req.headers.host = flat ? 'localhost' : requestHost(parsed[1]);
    req.rawHeaders.push('host', req.headers.host);
  }
  req[kHeadersCount] = req.rawHeaders.length;
  return req;
}

function listenerEvent(exchange, event, bytes) {
  if (event === 'drain') {
    if (exchange.req.socket) exchange.req.socket._touch();
    exchange.stalled = false;
    if (exchange.output !== null) {
      writeListenerChunk(exchange);
    } else {
      const cb = exchange.onwrite;
      exchange.onwrite = null;
      if (cb) cb();
    }
  } else if (event === 'data') {
    listenerData(exchange.req, bytes);
  } else if (event === 'end' && !exchange.req.destroyed) {
    const req = exchange.req;
    if (req[kReqFlags]) req[kReqFlags] &= ~R_PULLING;
    req.complete = true;
    req.push(null);
  }
}

// Non-escaping synchronous listeners can use two private records. The
// engine checks their source once, at listen(), and the host only offers
// this path for complete bodyless GET/HEAD requests. All other packets
// use the ordinary stream dispatcher, including upgrades and disconnects.
const checkListener = __es.node_simple_listener;
const sendSimple = __es.node_http_reply;
const originalEnd = OutgoingMessage.prototype.end;
const originalSet = OutgoingMessage.prototype.setHeader;
const originalHas = OutgoingMessage.prototype.hasHeader;
const originalDate = coreEvents.originalDate;
const statusOK = STATUS_CODES[200];
const streamHooks = originalStreams.httpHooks;
const apply = Reflect.apply;

function simplePlan(server, verified) {
  if (!checkListener || !(simpleHooks() || renewHttpHooks()) || !guard([server]) ||
      getPrototypeOf(server) !== Server.prototype ||
      !matches(server, kIncomingMessage, IncomingMessage) ||
      !matches(server, kServerResponse, ServerResponse) ||
      !matches(server, coreEvents.kCapture, false) ||
      !matches(server, 'emit') || !matches(server, 'joinDuplicateHeaders', undefined)) return null;
  const events = coreEvents.ownValue(server, '_events');
  if (!events || !guard([events]) || getPrototypeOf(events) !== null ||
      !matches(events, 'connection')) return null;
  const handler = coreEvents.ownValue(events, 'request');
  if (typeof handler !== 'function' || !matches(handler, 'call') ||
      getPrototypeOf(handler) !== Function.prototype) return null;
  const kind = verified && verified.handler === handler ? verified.kind : checkListener(handler);
  if (!kind) return null;
  return { __proto__: null, handler, kind, token: verified ? guard([server, events, handler]) : undefined };
}

function simpleHooks() {
  return intact(httpHooks.token) && intact(coreEvents.httpHooks.token) && intact(originalStreams.httpHooks.token);
}

// Loading an application can invalidate a guard without changing a hook.
// Try to renew them after 1, 2, 4, ... failed requests, so that a real and
// permanent change costs next to nothing.
let hookMisses = 0, hookRetry = 1;
function renewHttpHooks() {
  if (++hookMisses < hookRetry) return false;
  hookMisses = 0;
  if (hookRetry < 0x40000000) hookRetry *= 2;
  const renew = coreEvents.renewHooks;
  // Object.prototype comes first, before any other descriptor is read.
  const renewed = renew(coreEvents.httpHooks) && renew(httpHooks) && renew(originalStreams.httpHooks) &&
    renew(coreEvents.stringHooks) && renew(coreEvents.httpInitHooks) && renew(originalStreams.httpInitHooks);
  if (renewed) hookRetry = 1;
  return renewed;
}

function standardHooks() {
  return simpleHooks() && intact(coreEvents.httpInitHooks.token) &&
    intact(originalStreams.httpInitHooks.token) && intact(coreEvents.stringHooks.token);
}

// Preserve method lookup order. A helper called inside the listener can
// replace a method before a call, or even during argument evaluation.
const simpleMethods = {
  __proto__: null,
  get setHeader() {
    if (!this.full && matches(ServerResponse.prototype, 'setHeader') &&
        matches(OutgoingMessage.prototype, 'setHeader', originalSet)) return simpleHeader;
    const response = materialize(this);
    const method = response.setHeader;
    return (name, value) => apply(method, response, [name, value]);
  },
  get end() {
    if (!this.full && matches(ServerResponse.prototype, 'end') &&
        matches(OutgoingMessage.prototype, 'end', originalEnd)) return simpleEnd;
    const response = materialize(this);
    const method = response.end;
    return (...args) => apply(method, response, args);
  },
};

function simpleHeader(name, value) {
  if (this.name === undefined && typeof value === 'string') {
    const key = validateOutgoingHeader(name, value);
    this.key = key === undefined ? asciiLower(name) : key;
    this.name = name;
    this.value = value;
  } else {
    apply(originalSet, materialize(this), [name, value]);
  }
}

// When the listener only combines primitives with req.url and req.method,
// no other JS runs between dispatch and end. Keep that guarantee by using
// only native string checks here. Leave coercion and errors to real streams.
const directMethods = {
  __proto__: null,
  setHeader(name, value) {
    if (typeof name === 'string' && name.length && typeof value === 'string' &&
        intact(coreEvents.stringHooks.token)) {
      const key = headerName(name);
      if (key !== undefined && !invalidHeaderChar(value)) {
        this.key = key;
        this.name = name;
        this.value = value;
        return;
      }
    }
    materialize(this).setHeader(name, value);
  },
  end: simpleEnd,
};

function simpleEnd(chunk) {
  if (this.full) {
    if (arguments.length) this.full.res.end(chunk);
    else this.full.res.end();
    return;
  }
  if ((typeof chunk === 'string' || chunk == null) && (this.direct || simpleHooks()) &&
      matches(Buffer, 'from', bufferFrom) &&
      matches(STATUS_CODES, '200', statusOK) && matches(coreEvents.global, 'Date', originalDate) &&
      matches(originalDate.prototype, 'toUTCString', coreEvents.originalUTC) &&
      sendSimple(this.ticket, this.name, this.value, this.head ? '' : chunk ?? '')) return;
  apply(originalEnd, materialize(this), [chunk]);
}

// Non-string bodies, oversized payloads or changed hooks need real streams.
// The host keeps the full packet available until this callback returns.
// Restore the already validated header without repeating coercions. Neither
// the user's listener nor a connection event is replayed.
function materialize(state) {
  if (!state.full) {
    const raw = listenerCall(45, state.ticket, null);
    const packet = (decodePacket && decodePacket(raw)) || JSON.parse(listenDecoder.decode(raw));
    const live = connections.get(packet[8]);
    const socket = live || listenerSocket(state.server, packet);
    state.full = openExchange(state.server, state.pending, state.ticket, packet, null, socket);
    if (state.pending.set === originalMapSet) state.pending.set(state.ticket, state.full);
    if (live === undefined) keepSocket(socket);
    if (state.name !== undefined) {
      headerEntries(state.full.res)[state.key] = [state.name, state.value];
    }
  }
  return state.full.res;
}

function dispatchSimple(server, plan, pending, ticket, url, method) {
  const direct = plan.kind === 2;
  const response = {
    __proto__: direct ? directMethods : simpleMethods, direct, server, pending, ticket, head: method === 'HEAD',
    key: undefined, name: undefined, value: undefined, full: null,
  };
  try {
    plan.handler.call(server, { __proto__: null, url, method }, response);
  } catch (error) {
    if (response.full) response.full.res.destroy();
    else listenerCall(31, [ticket, 500, []], null);
    console.error(error);
  }
}

function listenerSocket(server, packet) {
  const socket = new Socket(kListener, packet, server[kAddress]);
  if (packet[7]) setInboundTls(socket, packet[7]);
  return socket;
}

// Later requests on the connection use this socket until either side closes it.
function keepSocket(socket) {
  if (socket[kConnection] !== 0) connections.set(socket[kConnection], socket);
}

function emitRequest(server, exchange, opened) {
  const socket = exchange.req.socket;
  if (opened) {
    keepSocket(socket);
    server.emit('connection', socket);
    // A listener can refuse the connection.
    if (socket.destroyed) return;
  } else if (socket.timeout !== 0 && socket[kTimer] !== null) {
    socket._touch();
  }
  const emitFn = server.emit;
  if (emitFn === eventEmit && intact && intact(coreEvents.httpHooks.token) && !server[kCapture]) {
    const events = server._events;
    if (events === undefined) return;
    const handler = events.request;
    if (typeof handler === 'function') {
      call2(handler, server, exchange.req, exchange.res);
      return;
    }
    if (handler === undefined) return;
    if (handler.length === 2) {
      const first = handler[0], second = handler[1];
      call2(first, server, exchange.req, exchange.res);
      call2(second, server, exchange.req, exchange.res);
      return;
    }
  }
  server.emit('request', exchange.req, exchange.res);
}

// The event, stream and HTTP constructors are all public hooks. Only
// initialize their standard layouts directly when none can observe the
// intermediate writes. Recheck on every request, including after await.
function standardListener(server, address, packet) {
  return matches(server, kAddress, address.value) &&
    matches(server, kIncomingMessage, IncomingMessage) &&
    matches(server, kServerResponse, ServerResponse) &&
    matches(server, 'joinDuplicateHeaders', undefined) &&
    matches(coreEvents.global, 'Object', coreEvents.originalObject) &&
    // Only this path installs stream state directly. Keep the additional
    // constructor checks off the private, non-escaping response path.
    (standardHooks() || renewHttpHooks()) && packet[1].charCodeAt(0) === 47;
}

// These are ordinary, independent instances. Keep the string keys in
// constructor order and the symbol fields outside the literals so the
// compiler can reuse one compact shape for each. Install even the unused
// private slots so preventExtensions() doesn't break later stream teardown.
function standardExchange(server, pending, ticket, packet, body, address, live) {
  const remoteAddress = packet[3];
  const exchange = buildExchange([packet[0], packet[1], packet[2], remoteAddress, packet[4],
    remoteAddress.includes(':') ? 'IPv6' : 'IPv4', packet[2].length, packet[0] !== 'HEAD', packet[5],
    null, ticket, packet[8] || 0], pending, address, live);
  // A replaced getter can change the hooks, so read it once they are used.
  if (body && body.byteLength) exchange.first = body;
  if (packet[7] && live === undefined) setInboundTls(exchange.req.socket, packet[7]);
  if (pending.set !== originalMapSet) pending.set(ticket, exchange);
  return exchange;
}

// `values` are the parts of an exchange that depend on its request, in the
// order of node_http_open.rs. Everything else is the same for one listener,
// or a new object listed in prepareOpen. That function calls this one with a
// marker for every value, so only copy them here. `live` is the socket of an
// earlier request on the same connection, or undefined.
function buildExchange(values, pending, address, live) {
  let socket = live;
  if (socket === undefined) {
    socket = {
      _events: undefined, _eventsCount: 0, _maxListeners: undefined,
      remoteAddress: values[3], remotePort: values[4], remoteFamily: values[5],
      localAddress: address.address, localPort: address.port,
      connecting: false, pending: false, readable: true, writable: true, destroyed: false,
      bytesRead: 0, bytesWritten: 0, timeout: 0,
    };
    originalStreams.setPrototypeOf(socket, Socket.prototype);
    originalStreams.initHttpSocket(socket);
    socket[kOwner] = null;
    socket[kTimer] = null;
    socket[kConnection] = values[11];
  }

  const req = {
    _readableState: undefined, _events: undefined, _eventsCount: 0, _maxListeners: undefined,
    socket, httpVersionMajor: 1, httpVersionMinor: 1, httpVersion: '1.1', complete: false,
    rawHeaders: values[2], rawTrailers: [], joinDuplicateHeaders: undefined,
    aborted: false, upgrade: false, url: values[1], method: values[0],
    statusCode: null, statusMessage: null, client: socket, _consuming: false, _dumped: false,
  };
  originalStreams.setPrototypeOf(req, IncomingMessage.prototype);
  originalStreams.initHttpReadable(req);
  initIncoming(req, values[6]);

  const res = {
    _writableState: undefined, _events: undefined, _eventsCount: 1, _maxListeners: undefined,
    sendDate: true, chunkedEncoding: false, shouldKeepAlive: true,
    useChunkedEncodingByDefault: true, strictContentLength: false,
    maxRequestsOnConnectionReached: false, _last: false, _header: null, _headerSent: false,
    _hasBody: values[7], _trailer: '', socket, req,
    statusCode: 200, statusMessage: undefined, _sent100: false, _expect_continue: false,
  };
  originalStreams.setPrototypeOf(res, ServerResponse.prototype);
  originalStreams.initHttpWritable(res, resOnFinish);
  initOutgoing(res);
  res[kSocket] = socket;
  socket[kOwner] = res;
  const exchange = {
    __proto__: null, req, res, pending, ticket: values[10], streamingInput: values[8],
    first: values[9], output: null, onwrite: null, stalled: false,
    turnBuf: null, turnLen: 0, headSnap: 0,
  };
  req[kExchange] = res[kExchange] = exchange;
  return exchange;
}

// Pin what the ordinary constructors read, and let the engine find the
// markers. Application code can run after dispatchListener() checked the hooks
// (a replaced byteLength getter or Map.prototype.set), so prove again that they
// are the original ones: a plan would keep a changed hook as the expected one.
// Wait for twice as many requests after every attempt, so an application that
// keeps changing a hook does not pay for a plan each time.
function prepareOpen(server, pending, address, packet) {
  if (openPacket === undefined || ++address.wait < address.retry) return;
  address.wait = 0;
  if (address.retry < 1024) address.retry *= 2;
  if (!intact(address.token) || !standardListener(server, address, packet)) return;
  const marks = [{}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}];
  const exchange = buildExchange(marks, pending, address.value, undefined);
  const { req, res } = exchange;
  const socket = req.socket, reading = req._readableState, writing = res._writableState;
  const { Stream, ReadableState, WritableState } = originalStreams;
  address.plan = __es.node_http_open_plan([
    // Prototypes and constructors. Every symbol and name on them is pinned,
    // and the value of each name listed after one.
    [Object.prototype, Function.prototype, 'call', Function.prototype[Symbol.hasInstance],
      EventEmitter, 'init', 'prototype', EventEmitter.init, EventEmitter.prototype, '_events', '_maxListeners', 'on',
      Stream, Stream.prototype, Readable, 'prototype', Readable.prototype, Writable, 'prototype', Writable.prototype,
      ReadableState, 'prototype', ReadableState.prototype, WritableState, 'prototype', WritableState.prototype,
      IncomingMessage, 'prototype', IncomingMessage.prototype,
      OutgoingMessage, 'prototype', OutgoingMessage.prototype,
      ServerResponse, 'prototype', ServerResponse.prototype, Socket.prototype,
      address.value, 'address', 'port'],
    // Only the listed properties of these matter.
    [stringPrototype, 'includes', 'charCodeAt', coreEvents.originalObject, 'create', 'getPrototypeOf',
      coreEvents.global, 'Object',
      server, kAddress, kIncomingMessage, kServerResponse, 'joinDuplicateHeaders'],
    // OPEN leaves out the second and seventh of these for a live socket.
    [exchange, socket, req, res, reading, writing, socket._events, req._events, res._events,
      reading.buffer, reading.pipes, req.rawTrailers],
    marks,
    ['IPv4', 'IPv6'],
  ]) || null;
}

function openExchange(server, pending, ticket, packet, body, socket) {
  const req = listenerRequest(server, socket, packet);
  const res = new server[kServerResponse](req);
  res.socket = socket;
  return registerExchange(server, pending, ticket, packet, body, socket, req, res);
}

function registerExchange(server, pending, ticket, packet, body, socket, req, res) {
  res[kSocket] = socket;
  socket[kOwner] = res;
  const exchange = {
    __proto__: null, req, res, pending, ticket, streamingInput: packet[5],
    first: body && body.byteLength ? body : null, output: null, onwrite: null, stalled: false,
    turnBuf: null, turnLen: 0, headSnap: 0,
  };
  req[kExchange] = res[kExchange] = exchange;
  if (pending.set !== originalMapSet) pending.set(ticket, exchange);
  return exchange;
}

function dispatchListener(server, pending, ticket, meta, body, address) {
  let exchange;
  try {
    // Try opening a binary 0x01 request packet BEFORE probing `pending.get(ticket)`:
    // monotonic request tickets never collide with existing pending entries, and
    // openPacket rejects non-0x01 packets ("drain"/"data"/"end") in a few Wasm ops.
    if (address !== undefined && address.plan !== null) {
      const opened = openPacket(address.plan, ticket, meta, connections);
      if (opened) {
        // An application can replace the typed array getter. Observe it
        // exactly once, before registering the exchange.
        if (body && body.byteLength) opened.first = body;
        exchange = opened;
        const res = exchange.res;
        if (pending.set !== originalMapSet) pending.set(ticket, exchange);
        const socket = exchange.req.socket;
        // Only the socket of a new connection already has its owner.
        const opens = socket[kOwner] === res;
        if (!opens) socket[kOwner] = res;
        emitRequest(server, exchange, opens);
        if (res[kExchange] === exchange && pending.set === originalMapSet) pending.set(ticket, exchange);
        return;
      }
      if (opened === false) address.plan = null;
    }
    exchange = pending.size === 0 ? undefined : pending.get(ticket);
    // "drain", "data" or "end", with quotes. Only upgrades have other events.
    if (exchange && !exchange.upgrade && meta[0] === 34 &&
        address && intact(address.token) && matches(coreEvents.global, 'JSON', coreEvents.originalJSON) &&
        matches(coreEvents.originalJSON, 'parse', coreEvents.originalJSONParse)) {
      const size = meta.byteLength;
      listenerEvent(exchange, size === 7 ? 'drain' : size === 6 ? 'data' : 'end', body);
      return;
    }
    const decoded = decodePacket ? decodePacket(meta) : null;
    const nativePacket = !exchange && address && intact(address.token) &&
      (decoded != null || (matches(coreEvents.global, 'JSON', coreEvents.originalJSON) &&
        matches(coreEvents.originalJSON, 'parse', coreEvents.originalJSONParse)));
    const packet = decoded != null ? decoded : JSON.parse(listenDecoder.decode(meta));
    if (exchange) {
      if (exchange.upgrade) dispatchUpgradeEvent(exchange, packet, body);
      else listenerEvent(exchange, packet, body);
      return;
    }
    // A late notification can follow an early response.
    if (!ArrayIsArray(packet)) return;
    if (packet[6] && (server.listenerCount('upgrade') || !server.listenerCount('request'))) {
      dispatchUpgrade(server, pending, ticket, packet, body);
      return;
    }
    const live = connections.get(packet[8]);
    let socket;
    if (nativePacket && !packet[6] && standardListener(server, address, packet)) {
      exchange = standardExchange(server, pending, ticket, packet, body, address.value, live);
      if (address.plan === null && packet[8] && !packet[7]) prepareOpen(server, pending, address, packet);
      socket = exchange.req.socket;
    } else {
      socket = live || listenerSocket(server, packet);
      exchange = openExchange(server, pending, ticket, packet, body, socket);
    }
    emitRequest(server, exchange, live === undefined);
    if (exchange.res[kExchange] === exchange && pending.set === originalMapSet) pending.set(ticket, exchange);
  } catch (error) {
    if (exchange) {
      if (exchange.upgrade) exchange.socket.destroy();
      else exchange.res.destroy();
    } else {
      listenerCall(31, [ticket, 500, []], null);
    }
    console.error(error);
  }
}

function listenerPem(value, name) {
  if (value == null) return undefined;
  if (typeof value === 'string') return value || undefined;
  if (value instanceof U8) return value.byteLength ? listenDecoder.decode(value) : undefined;
  throw makeNodeError(TypeError, 'ERR_INVALID_ARG_TYPE', 'TLS ' + name + ' must be a PEM string or Buffer');
}

function closeServerNT(server, cb, notRunning) {
  server.emit('close');
  if (typeof cb === 'function') {
    if (notRunning) cb(makeNodeError(Error, 'ERR_SERVER_NOT_RUNNING', 'Server is not running.'));
    else cb();
  }
}
function emitListeningNT(server) {
  if (server.listening) server.emit('listening');
}

class Server extends EventEmitter {
  constructor(options, requestListener) {
    super();
    if (typeof options === 'function') {
      requestListener = options;
      options = {};
    } else if (options === null || options === undefined) {
      options = {};
    } else if (typeof options !== 'object') {
      throw ERR_INVALID_ARG_TYPE('options', 'of type object', options);
    }
    this[kIncomingMessage] = options.IncomingMessage || IncomingMessage;
    this[kServerResponse] = options.ServerResponse || ServerResponse;
    this.joinDuplicateHeaders = options.joinDuplicateHeaders;
    this.requireHostHeader = options.requireHostHeader !== false;
    this.listening = false;
    this.timeout = 0;
    this.keepAliveTimeout = 5000;
    this.maxHeadersCount = null;
    this.maxRequestsPerSocket = 0;
    this.headersTimeout = 60000;
    this.requestTimeout = 300000;
    this.connectionsCheckingInterval = 30000;
    this[kAddress] = null;
    if (requestListener) this.on('request', requestListener);
  }

  listen(...args) {
    if (this.listening) throw makeNodeError(Error, 'ERR_SERVER_ALREADY_LISTEN', 'Server is already listening');
    const cb = typeof args[args.length - 1] === 'function' ? args.pop() : undefined;
    const first = args[0];
    const options = first && typeof first === 'object' ? first : null;
    if ((options && (options.path || options.fd !== undefined)) || (typeof first === 'string' && Number.isNaN(+first))) {
      throw makeNodeError(Error, 'ENOTSUP', 'Only TCP port listeners are supported');
    }
    let port = +(options ? options.port ?? 0 : first ?? 0);
    if (!NumberIsInteger(port) || port < 0 || port > 65535) {
      throw ERR_OUT_OF_RANGE('port', '>= 0 and <= 65535', port);
    }
    let host = (options ? options.host : typeof args[1] === 'string' ? args[1] : null) || '127.0.0.1';
    if (typeof host !== 'string') throw ERR_INVALID_ARG_TYPE('host', 'string', host);
    let plan = null, address;
    if (startListener && controlListener) {
      if (!listenEncoder) {
        __es.node_io_bind(new U8(0));
        listenEncoder = new TextEncoder();
        listenDecoder = new TextDecoder();
      }
      plan = simplePlan(this);
      const settings = { host, port, simple_requests: !!plan, encrypted: !!this.encrypted, flat_headers: true, connections: true, binary_requests: true };
      if (settings.encrypted && this._tlsOptions) {
        const tls = this._tlsOptions;
        if (tls.requestCert) throw makeNodeError(Error, 'ENOTSUP', 'TLS client authentication is not supported');
        settings.cert = listenerPem(tls.cert, 'cert');
        settings.key = listenerPem(tls.key, 'key');
      }
      const meta = listenEncoder.encode(JSON.stringify(settings));
      // Bounded by the host's in-flight requests, including streaming bodies.
      // Each listen has its own map so close and re-listen can overlap.
      const pending = new Map();
      const ticket = startListener(meta, (rid, head, bytes) => {
        if (rid > 0) {
          if (typeof head !== 'string') {
            dispatchListener(this, pending, rid, head, bytes, address);
          } else {
            // The listening event can change the event map, including by
            // removing its own once listener. Pin the final state on first use.
            if (plan && !plan.token) plan = simplePlan(this, plan);
            if (plan && intact(plan.token) && simpleHooks()) {
              dispatchSimple(this, plan, pending, rid, head, bytes);
            } else {
              plan = null;
              dispatchListener(this, pending, rid, listenerCall(45, rid, null), null);
            }
          }
        } else if (rid < 0) {
          cancelListenerRequest(pending, -rid);
        } else {
          // No request has ticket zero. The packet is a connection ID.
          connectionEnded(+listenDecoder.decode(head));
        }
      });
      if (ticket < 0) {
        const raw = __es.node_last_error() || 'EINVAL';
        const code = raw.split('\n')[0];
        const err = makeNodeError(Error, code, 'listen ' + code + ' ' + host + ':' + port);
        err.address = host;
        err.port = port;
        err.syscall = 'listen';
        nextTick(() => this.emit('error', err));
        return this;
      }
      if (ticket > 0) {
        this[kListener] = ticket;
        const addr = JSON.parse(listenDecoder.decode(listenerCall(30, ticket, null)));
        host = addr[0];
        port = addr[1];
        if (this[kRef] === false) this.unref();
      }
    }
    const bound = { address: host, family: host.includes(':') ? 'IPv6' : 'IPv4', port };
    this[kAddress] = bound;
    const Decoder = coreEvents.originalDecoder;
    if (guard && listenDecoder && Decoder && matches(Decoder.prototype, 'decode', coreEvents.originalDecode)) {
      const token = guard([bound, listenDecoder, Decoder.prototype]);
      if (token && !hasOwn(listenDecoder, 'decode') && getPrototypeOf(listenDecoder) === Decoder.prototype) {
        address = { value: bound, token, plan: null, wait: 0, retry: 1 };
      }
    }
    this.listening = true;
    if (cb) this.once('listening', cb);
    nextTick(emitListeningNT, this);
    return this;
  }

  address() {
    const a = this[kAddress];
    return this.listening && a !== null ? { address: a.address, family: a.family, port: a.port } : null;
  }

  close(cb) {
    const notRunning = !this.listening;
    if (this[kListener]) {
      listenerCall(32, this[kListener], null);
      this[kListener] = 0;
    }
    this.listening = false;
    nextTick(closeServerNT, this, cb, notRunning);
    return this;
  }

  setTimeout(msecs, callback) {
    this.timeout = msecs;
    if (typeof callback === 'function') this.on('timeout', callback);
    return this;
  }

  closeAllConnections() {}
  closeIdleConnections() {}
  ref() {
    this[kRef] = true;
    if (this[kListener]) listenerCall(33, [this[kListener], true], null);
    return this;
  }
  unref() {
    this[kRef] = false;
    if (this[kListener]) listenerCall(33, [this[kListener], false], null);
    return this;
  }

  // Dispatches a Web Request to the 'request' listeners and resolves to the
  // Web Response they produce. `info` may carry remoteAddress, remotePort and
  // encrypted.
  handleFetch(request, info) {
    const server = this;
    return new Promise(function handleFetchExecutor(resolve, reject) {
      const url = String(request.url);
      const encrypted = info && info.encrypted !== undefined ? !!info.encrypted : startsWithAsciiCI(url, 'https:');
      const socket = new Socket({
        encrypted,
        remoteAddress: info && info.remoteAddress,
        remotePort: info && info.remotePort,
        remoteFamily: info && info.remoteFamily,
        localAddress: server[kAddress] !== null ? server[kAddress].address : undefined,
        localPort: server[kAddress] !== null ? server[kAddress].port : undefined,
      });
      const req = new server[kIncomingMessage](socket);
      setHttp11(req);
      if (server.joinDuplicateHeaders) req.joinDuplicateHeaders = true;
      req.method = request.method;
      req.url = requestTarget(url);
      const hasBody = request.method !== 'GET' && request.method !== 'HEAD' && request.body !== null && request.body !== undefined;
      req._setWebHeaders(request.headers);
      if (req.headers.host === undefined) {
        const hostVal = requestHost(url);
        if (hostVal) {
          req.headers.host = hostVal;
          req.rawHeaders.push('host', hostVal);
        }
      }
      if (hasBody && req.headers['content-length'] === undefined && req.headers['transfer-encoding'] === undefined) {
        req.headers['transfer-encoding'] = 'chunked';
        req.rawHeaders.push('transfer-encoding', 'chunked');
      }
      req[kHeadersCount] = req.rawHeaders.length;
      req._setWebBody(hasBody ? request.body : null);
      const res = new server[kServerResponse](req);
      res.socket = socket;
      res[kSocket] = socket;
      res[kSink] = { resolve, reject };
      socket[kOwner] = res;

      const signal = request.signal;
      if (signal && typeof signal.addEventListener === 'function') {
        const onAbort = function onAbort() {
          if (res.writableFinished) return;
          if (!req.destroyed) req.destroy(connResetException('aborted'));
          if (!res.destroyed) res.destroy();
          socket._close(false);
        };
        if (signal.aborted) {
          nextTick(onAbort);
        } else {
          signal.addEventListener('abort', onAbort, { once: true });
          res.once('close', function removeAbort() { signal.removeEventListener('abort', onAbort); });
        }
      }

      try {
        server.emit('connection', socket);
        server.emit('request', req, res);
      } catch (error) {
        if (!res.destroyed) res.destroy(error);
        reject(error);
      }
    });
  }
}

const httpHooks = coreEvents.hookGuard([Server.prototype, IncomingMessage, IncomingMessage.prototype,
  Socket.prototype, ServerResponse, ServerResponse.prototype, OutgoingMessage, OutgoingMessage.prototype]);

function createServer(opts, requestListener) {
  return new Server(opts, requestListener);
}

function request(url, options, cb) {
  return new ClientRequest(url, options, cb);
}

function get(url, options, cb) {
  const req = request(url, options, cb);
  req.end();
  return req;
}

function setMaxIdleHTTPParsers(max) {
  if (typeof max !== 'number') throw ERR_INVALID_ARG_TYPE('max', 'of type number', max);
  if (!NumberIsInteger(max) || max < 1) throw ERR_OUT_OF_RANGE('max', '>= 1', max);
}

const httpObj = {
  _connectionListener: noop,
  METHODS,
  STATUS_CODES,
  Agent,
  ClientRequest,
  IncomingMessage,
  OutgoingMessage,
  Server,
  ServerResponse,
  createServer,
  validateHeaderName: exportedValidateHeaderName,
  validateHeaderValue: exportedValidateHeaderValue,
  get,
  request,
  setMaxIdleHTTPParsers,
  maxHeaderSize,
  WebSocket: globalThis.WebSocket,
  CloseEvent: globalThis.CloseEvent,
  MessageEvent: globalThis.MessageEvent,
  setGlobalProxyFromEnv: function setGlobalProxyFromEnv() { return noop; },
};
const WebSocket = httpObj.WebSocket;
const CloseEvent = httpObj.CloseEvent;
const MessageEvent = httpObj.MessageEvent;
const setGlobalProxyFromEnv = httpObj.setGlobalProxyFromEnv;
Object.defineProperty(httpObj, 'globalAgent', {
  __proto__: null,
  configurable: true,
  enumerable: true,
  get() { return defaultHttpAgent; },
  set(value) { defaultHttpAgent = value; },
});

export default httpObj;
export {
  Agent, ClientRequest, IncomingMessage, OutgoingMessage, Server, ServerResponse,
  createServer, request, get, setMaxIdleHTTPParsers,
  WebSocket, CloseEvent, MessageEvent, setGlobalProxyFromEnv,
};
