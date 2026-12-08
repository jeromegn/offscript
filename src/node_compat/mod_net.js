// node:net — virtual TCP sockets over Offscript's opt-in Host hooks
// (src/node_compat/io_host.rs), extending Duplex from node:stream.
// Zero RegExp literals (runtime source rule).
import { Duplex } from 'node:stream';
import { Buffer } from 'node:buffer';

const core = __es.node_core;
const EventEmitter = core.EventEmitter;
const { makeNodeError, ERR_INVALID_ARG_TYPE, ERR_OUT_OF_RANGE } = core.errors;
const nextTick = core.process.nextTick;
const encoder = new TextEncoder();
const decoder = new TextDecoder();

const hostIoBind = typeof __es.node_io_bind === 'function' ? __es.node_io_bind : null;
const hostTcpStart = typeof __es.node_tcp_start === 'function' ? __es.node_tcp_start : null;
const hostTcpCtl = typeof __es.node_tcp_ctl === 'function' ? __es.node_tcp_ctl : null;
const hostLastError = typeof __es.node_last_error === 'function' ? __es.node_last_error : () => null;
const getAsyncFrame = typeof __es.node_async_frame_get === 'function' ? __es.node_async_frame_get : null;
const setAsyncFrame = typeof __es.node_async_frame_set === 'function' ? __es.node_async_frame_set : null;

if (hostIoBind) hostIoBind(new Uint8Array(0));

const EV_CONNECTED = 1;
const EV_DATA = 2;
const EV_EOF = 3;
const EV_ERROR = 4;
const EV_TLS_UPGRADED = 5;
const EV_RETIRED = 6;

const TCP_OP_WRITE = 1;
const TCP_OP_END = 2;
const TCP_OP_DESTROY = 3;
const TCP_OP_UPGRADE_TLS = 4;

const ERRNO_MAP = {
  ECONNREFUSED: -111,
  ECONNRESET: -104,
  EPIPE: -32,
  ETIMEDOUT: -110,
  ENOTFOUND: -3008,
  EACCES: -13,
  EINVAL: -22,
  EMFILE: -24,
  ENOTSUP: -95,
  EHOSTUNREACH: -113,
  ENETUNREACH: -101,
};

function makeSysError(code, message, syscall, address, port) {
  const err = new Error(message || code);
  err.code = code || 'ECONNREFUSED';
  err.errno = ERRNO_MAP[err.code] ?? -1;
  if (syscall) err.syscall = syscall;
  if (address !== undefined) err.address = address;
  if (port !== undefined) err.port = port;
  return err;
}

function parseLastError(fallbackCode, fallbackMsg) {
  const raw = hostLastError();
  if (typeof raw === 'string' && raw.length > 0) {
    const nl = raw.indexOf('\n');
    if (nl !== -1) return [raw.slice(0, nl), raw.slice(nl + 1)];
    return [fallbackCode, raw];
  }
  return [fallbackCode, fallbackMsg];
}

// ---------------------------------------------------------------------------
// IPv4 / IPv6 validation (strict RFC, zero RegExp).

function isHexDigit(c) {
  return (c >= 48 && c <= 57) || (c >= 65 && c <= 70) || (c >= 97 && c <= 102);
}

export function isIPv4(input) {
  if (typeof input !== 'string' || input.length < 7 || input.length > 15) return false;
  let octets = 0;
  let i = 0;
  const n = input.length;
  while (i < n) {
    if (octets >= 4) return false;
    const start = i;
    let val = 0;
    while (i < n) {
      const c = input.charCodeAt(i);
      if (c === 46) break; // '.'
      if (c < 48 || c > 57) return false;
      val = val * 10 + (c - 48);
      if (val > 255) return false;
      i++;
    }
    const len = i - start;
    if (len === 0 || (len > 1 && input.charCodeAt(start) === 48)) return false;
    octets++;
    if (i < n) {
      i++; // skip '.'
      if (i === n) return false; // trailing dot
    }
  }
  return octets === 4;
}

export function isIPv6(input) {
  if (typeof input !== 'string' || input.length < 2 || input.length > 45) return false;
  const n = input.length;
  let groups = 0;
  let doubleColon = false;
  let i = 0;

  if (input.charCodeAt(0) === 58) {
    if (input.charCodeAt(1) !== 58) return false;
    doubleColon = true;
    i = 2;
    if (i === n) return true; // "::"
  }

  while (i < n) {
    if (groups >= 8) return false;
    const start = i;
    let sawDot = false;
    while (i < n) {
      const c = input.charCodeAt(i);
      if (c === 58) break; // ':'
      if (c === 46) {
        sawDot = true;
        break;
      }
      if (!isHexDigit(c)) return false;
      i++;
    }
    if (sawDot) {
      const tail = input.slice(start);
      if (!isIPv4(tail)) return false;
      groups += 2;
      i = n;
      break;
    }
    const len = i - start;
    if (len === 0 || len > 4) return false;
    groups++;
    if (i < n) {
      i++; // skip ':'
      if (i === n) return false; // trailing single ':'
      if (input.charCodeAt(i) === 58) {
        if (doubleColon) return false;
        doubleColon = true;
        i++;
        if (i === n) break; // trailing '::'
      }
    }
  }
  return doubleColon ? groups < 8 : groups === 8;
}

export function isIP(input) {
  if (isIPv4(input)) return 4;
  if (isIPv6(input)) return 6;
  return 0;
}

// ---------------------------------------------------------------------------
// Argument normalization for net.connect / Socket.prototype.connect.

function isConnectArgsArray(args) {
  return args.length > 0 && Array.isArray(args[0]) && args[0]._normalized;
}

export function _normalizeArgs(args) {
  if (args.length === 0) return [{}, null];
  const arg0 = args[0];
  let options = {};
  if (arg0 !== null && typeof arg0 === 'object') {
    options = Object.assign({}, arg0);
  } else if (typeof arg0 === 'string') {
    const port = Number(arg0);
    if (Number.isInteger(port) && port >= 0 && port <= 65535 && arg0.trim() !== '') {
      options.port = port;
      if (typeof args[1] === 'string') options.host = args[1];
    } else {
      options.path = arg0;
    }
  } else if (typeof arg0 === 'number') {
    options.port = arg0;
    if (typeof args[1] === 'string') options.host = args[1];
  }
  const last = args[args.length - 1];
  const cb = typeof last === 'function' ? last : null;
  const arr = [options, cb];
  arr._normalized = true;
  return arr;
}

function toBuffer(chunk, encoding) {
  if (Buffer.isBuffer(chunk)) return chunk;
  if (ArrayBuffer.isView(chunk)) {
    return Buffer.from(chunk.buffer, chunk.byteOffset, chunk.byteLength);
  }
  return Buffer.from(String(chunk), encoding || 'utf8');
}

// ---------------------------------------------------------------------------
// Socket (Duplex)

const kTcpId = Symbol('kTcpId');
const kConnectTls = Symbol('kConnectTls');
const kAdoptSocket = Symbol('kAdoptSocket');
const kDeliver = Symbol('kDeliver');

export class Socket extends Duplex {
  constructor(options) {
    const opts = options && typeof options === 'object' ? options : {};
    super({
      allowHalfOpen: Boolean(opts.allowHalfOpen),
      readable: opts.readable !== false,
      writable: opts.writable !== false,
      highWaterMark: opts.highWaterMark,
      readableHighWaterMark: opts.readableHighWaterMark,
      writableHighWaterMark: opts.writableHighWaterMark,
      signal: opts.signal,
      autoDestroy: opts.autoDestroy !== false,
      emitClose: opts.emitClose !== false,
    });
    this[kTcpId] = 0;
    this._connecting = false;
    this._pending = true;
    this._pendingWrites = [];
    this._pendingEnd = false;
    this._bytesRead = 0;
    this._bytesWritten = 0;
    this._remoteAddress = undefined;
    this._remotePort = undefined;
    this._remoteFamily = undefined;
    this._localAddress = undefined;
    this._localPort = undefined;
    this._timeoutMs = 0;
    this._timeoutHandle = null;
    this._noDelay = Boolean(opts.noDelay);
    this._keepAlive = Boolean(opts.keepAlive);
    this._keepAliveDelay = opts.keepAliveInitialDelay || 0;
    this._referenced = true;
    this._hadError = false;
    this._asyncFrame = null;
    this._tlsForward = null;
    this._adoptedParent = null;
    this._onTlsUpgraded = null;
    this._tlsServerName = null;
    this._autoSelectFamilyAttemptedAddresses = [];

    if (opts.signal) {
      this._attachSignal(opts.signal);
    }
  }

  get connecting() { return this._connecting; }
  get pending() { return this._pending; }
  get bytesRead() { return this._bytesRead; }
  get bytesWritten() { return this._bytesWritten; }
  get bufferSize() { return this.writableLength; }
  get remoteAddress() { return this._remoteAddress; }
  get remotePort() { return this._remotePort; }
  get remoteFamily() { return this._remoteFamily; }
  get localAddress() { return this._localAddress; }
  get localPort() { return this._localPort; }
  get timeout() { return this._timeoutMs || undefined; }
  get autoSelectFamilyAttemptedAddresses() { return this._autoSelectFamilyAttemptedAddresses; }

  get readyState() {
    if (this._connecting) return 'opening';
    if (this.readable && this.writable) return 'open';
    if (this.readable && !this.writable) return 'readOnly';
    if (!this.readable && this.writable) return 'writeOnly';
    return 'closed';
  }

  address() {
    if (!this._localAddress && !this._localPort) return {};
    return {
      address: this._localAddress || '127.0.0.1',
      family: isIPv6(this._localAddress || '') ? 'IPv6' : 'IPv4',
      port: this._localPort || 0,
    };
  }

  setNoDelay(noDelay = true) {
    this._noDelay = Boolean(noDelay);
    return this;
  }

  setKeepAlive(enable = false, initialDelay = 0) {
    this._keepAlive = Boolean(enable);
    this._keepAliveDelay = initialDelay;
    return this;
  }

  ref() {
    this._referenced = true;
    return this;
  }

  unref() {
    this._referenced = false;
    return this;
  }

  setTimeout(msecs, callback) {
    if (typeof msecs !== 'number' || !Number.isFinite(msecs) || msecs < 0) {
      msecs = 0;
    }
    this._timeoutMs = msecs;
    if (typeof callback === 'function') {
      this.once('timeout', callback);
    }
    this._resetTimeout();
    return this;
  }

  _resetTimeout() {
    if (this._timeoutHandle !== null) {
      clearTimeout(this._timeoutHandle);
      this._timeoutHandle = null;
    }
    if (this._timeoutMs > 0 && !this.destroyed) {
      this._timeoutHandle = setTimeout(() => {
        this._timeoutHandle = null;
        if (!this.destroyed) this.emit('timeout');
      }, this._timeoutMs);
    }
  }

  _clearTimeout() {
    if (this._timeoutHandle !== null) {
      clearTimeout(this._timeoutHandle);
      this._timeoutHandle = null;
    }
  }

  _attachSignal(signal) {
    if (!signal) return;
    if (signal.aborted) {
      nextTick(() => this.destroy(new core.AbortError()));
      return;
    }
    const onAbort = () => this.destroy(new core.AbortError());
    signal.addEventListener('abort', onAbort, { once: true });
    this.once('close', () => signal.removeEventListener('abort', onAbort));
  }

  connect(...args) {
    const normalized = isConnectArgsArray(args) ? args[0] : _normalizeArgs(args);
    const options = normalized[0] || {};
    const cb = normalized[1];
    return this[kConnectTls](options, null, cb);
  }

  [kConnectTls](options, tlsServerName, cb) {
    if (typeof cb === 'function') {
      this.once(tlsServerName !== null ? 'secureConnect' : 'connect', cb);
    }
    if (options.signal) {
      this._attachSignal(options.signal);
    }
    if (options.noDelay !== undefined) this._noDelay = Boolean(options.noDelay);
    if (options.keepAlive !== undefined) this._keepAlive = Boolean(options.keepAlive);
    if (options.keepAliveInitialDelay !== undefined) this._keepAliveDelay = options.keepAliveInitialDelay;
    if (options.timeout !== undefined) this.setTimeout(options.timeout);

    if (options.path) {
      nextTick(() => {
        this.destroy(makeSysError('ENOTSUP', `connect ENOTSUP ${options.path}`, 'connect'));
      });
      return this;
    }

    const port = Number(options.port);
    if (!Number.isInteger(port) || port < 0 || port > 65535) {
      throw makeNodeError(
        RangeError,
        'ERR_SOCKET_BAD_PORT',
        `Port should be >= 0 and < 65536. Received ${options.port}.`,
      );
    }
    const host = options.host || 'localhost';
    this._remoteAddress = host;
    this._remotePort = port;
    this._remoteFamily = isIPv6(host) ? 'IPv6' : 'IPv4';
    this._connecting = true;
    this._pending = true;
    this._tlsServerName = tlsServerName;
    this._asyncFrame = getAsyncFrame ? getAsyncFrame() : null;

    if (!hostTcpStart) {
      nextTick(() => {
        this._connecting = false;
        this.destroy(makeSysError('ECONNREFUSED', `connect ECONNREFUSED ${host}:${port}`, 'connect', host, port));
      });
      return this;
    }

    const meta = encoder.encode(JSON.stringify([host, port, tlsServerName]));
    const self = this;
    const onEvent = (event, metaBytes, dataBytes) => {
      const target = self._tlsForward || self;
      const frame = target._asyncFrame;
      const prev = getAsyncFrame ? getAsyncFrame() : null;
      if (setAsyncFrame) setAsyncFrame(frame);
      try {
        target[kDeliver](event, metaBytes, dataBytes);
      } finally {
        if (setAsyncFrame) setAsyncFrame(prev);
      }
    };

    const id = hostTcpStart(meta, onEvent);
    if (!id || id <= 0) {
      const [code, msg] = parseLastError('ECONNREFUSED', `connect ECONNREFUSED ${host}:${port}`);
      this._connecting = false;
      nextTick(() => {
        this.destroy(makeSysError(code, msg, 'connect', host, port));
      });
      return this;
    }

    this[kTcpId] = id;
    this._resetTimeout();
    return this;
  }

  // Used by node:tls for STARTTLS upgrade on an already-connected Socket.
  [kAdoptSocket](parentSocket, servername, onUpgraded) {
    this[kTcpId] = parentSocket[kTcpId];
    this._remoteAddress = parentSocket._remoteAddress;
    this._remotePort = parentSocket._remotePort;
    this._remoteFamily = parentSocket._remoteFamily;
    this._localAddress = parentSocket._localAddress;
    this._localPort = parentSocket._localPort;
    this._asyncFrame = getAsyncFrame ? getAsyncFrame() : parentSocket._asyncFrame;
    this._connecting = true;
    this._pending = false;
    this._onTlsUpgraded = onUpgraded;
    this._adoptedParent = parentSocket;
    parentSocket._tlsForward = this;
    parentSocket[kTcpId] = 0;
    parentSocket._clearTimeout();

    if (!hostTcpCtl || !this[kTcpId]) {
      nextTick(() => this.destroy(makeSysError('ENOTSUP', 'TLS upgrade is not supported', 'tls')));
      return;
    }
    const sniBytes = encoder.encode(servername || '');
    const ok = hostTcpCtl(TCP_OP_UPGRADE_TLS, this[kTcpId], sniBytes);
    if (!ok) {
      const [code, msg] = parseLastError('ENOTSUP', 'TLS upgrade is not supported');
      nextTick(() => this.destroy(makeSysError(code, msg, 'tls')));
    }
  }

  [kDeliver](event, metaBytes, dataBytes) {
    if (this.destroyed && event !== EV_RETIRED) return;
    if (event === EV_CONNECTED) {
      this._connecting = false;
      this._pending = false;
      if (metaBytes && metaBytes.byteLength > 0) {
        try {
          const [la, lp, ra, rp] = JSON.parse(decoder.decode(metaBytes));
          if (la) this._localAddress = la;
          if (lp !== null && lp !== undefined) this._localPort = lp;
          if (ra) {
            this._remoteAddress = ra;
            this._remoteFamily = isIPv6(ra) ? 'IPv6' : 'IPv4';
          }
          if (rp !== null && rp !== undefined) this._remotePort = rp;
        } catch {}
      }
      this._resetTimeout();
      this._flushPendingWrites();
      this.emit('connect');
      if (this._tlsServerName !== null) {
        if (typeof this._onDirectTlsConnect === 'function') {
          this._onDirectTlsConnect();
        }
        this.emit('secureConnect');
      }
      this.emit('ready');
      return;
    }
    if (event === EV_TLS_UPGRADED) {
      this._connecting = false;
      this._pending = false;
      let alpn = null;
      if (metaBytes && metaBytes.byteLength > 0) {
        try {
          alpn = JSON.parse(decoder.decode(metaBytes));
        } catch {}
      }
      this._resetTimeout();
      this._flushPendingWrites();
      if (typeof this._onTlsUpgraded === 'function') {
        const fn = this._onTlsUpgraded;
        this._onTlsUpgraded = null;
        fn(alpn);
      }
      this.emit('secureConnect');
      this.emit('ready');
      return;
    }
    if (event === EV_DATA) {
      this._resetTimeout();
      if (dataBytes && dataBytes.byteLength > 0) {
        const buf = Buffer.from(dataBytes.buffer, dataBytes.byteOffset, dataBytes.byteLength);
        this._bytesRead += buf.byteLength;
        this.push(buf);
      }
      return;
    }
    if (event === EV_EOF) {
      this._resetTimeout();
      this.push(null);
      if (!this.allowHalfOpen && !this.writableEnded && !this.destroyed) {
        this.end();
      }
      return;
    }
    if (event === EV_ERROR) {
      this._connecting = false;
      this[kTcpId] = 0;
      let code = 'ECONNRESET';
      let msg = 'socket error';
      if (metaBytes && metaBytes.byteLength > 0) {
        try {
          const pair = JSON.parse(decoder.decode(metaBytes));
          if (Array.isArray(pair)) {
            code = pair[0] || code;
            msg = pair[1] || msg;
          }
        } catch {}
      }
      this._hadError = true;
      this._failPendingWrites(makeSysError(code, msg, 'tcp', this._remoteAddress, this._remotePort));
      this.destroy(makeSysError(code, msg, 'tcp', this._remoteAddress, this._remotePort));
      return;
    }
    if (event === EV_RETIRED) {
      this._connecting = false;
      this[kTcpId] = 0;
      this._clearTimeout();
      this._failPendingWrites(makeSysError('ECONNRESET', 'socket retired', 'tcp'));
      if (!this.destroyed) {
        this.destroy();
      }
    }
  }

  _flushPendingWrites() {
    if (this._pendingWrites.length > 0) {
      const queued = this._pendingWrites;
      this._pendingWrites = [];
      for (let i = 0; i < queued.length; i++) {
        const { buf, cb } = queued[i];
        this._doWrite(buf, cb);
      }
    }
    if (this._pendingEnd) {
      const endCb = this._pendingEnd;
      this._pendingEnd = false;
      if (this[kTcpId] && hostTcpCtl) {
        hostTcpCtl(TCP_OP_END, this[kTcpId], null);
      }
      if (typeof endCb === 'function') endCb();
    }
  }

  _failPendingWrites(err) {
    if (this._pendingWrites.length > 0) {
      const queued = this._pendingWrites;
      this._pendingWrites = [];
      for (let i = 0; i < queued.length; i++) {
        const cb = queued[i].cb;
        if (typeof cb === 'function') cb(err);
      }
    }
    if (typeof this._pendingEnd === 'function') {
      const cb = this._pendingEnd;
      this._pendingEnd = false;
      cb(err);
    }
  }

  _doWrite(buf, cb) {
    if (!this[kTcpId] || !hostTcpCtl) {
      cb(makeSysError('EPIPE', 'This socket has been ended by the other party', 'write'));
      return;
    }
    this._resetTimeout();
    const ok = hostTcpCtl(TCP_OP_WRITE, this[kTcpId], buf);
    if (!ok) {
      const [code, msg] = parseLastError('EPIPE', 'write EPIPE');
      cb(makeSysError(code, msg, 'write'));
      return;
    }
    this._bytesWritten += buf.byteLength;
    cb();
  }

  _read() {
    // Push-driven by host `deliver_tcp_data`.
  }

  _write(chunk, encoding, callback) {
    const buf = toBuffer(chunk, encoding);
    if (this._connecting) {
      this._pendingWrites.push({ buf, cb: callback });
      return;
    }
    this._doWrite(buf, callback);
  }

  _writev(chunks, callback) {
    const bufs = new Array(chunks.length);
    for (let i = 0; i < chunks.length; i++) {
      bufs[i] = toBuffer(chunks[i].chunk, chunks[i].encoding);
    }
    const merged = bufs.length === 1 ? bufs[0] : Buffer.concat(bufs);
    if (this._connecting) {
      this._pendingWrites.push({ buf: merged, cb: callback });
      return;
    }
    this._doWrite(merged, callback);
  }

  _final(callback) {
    if (this._connecting) {
      this._pendingEnd = callback;
      return;
    }
    if (this[kTcpId] && hostTcpCtl) {
      hostTcpCtl(TCP_OP_END, this[kTcpId], null);
    }
    callback();
  }

  _destroy(err, callback) {
    this._clearTimeout();
    this._connecting = false;
    this._asyncFrame = null;
    this._onTlsUpgraded = null;
    this._onDirectTlsConnect = null;
    if (err) this._hadError = true;
    this._failPendingWrites(err || makeSysError('ERR_SOCKET_CLOSED', 'Socket is closed'));
    const id = this[kTcpId];
    this[kTcpId] = 0;
    if (id && hostTcpCtl) {
      hostTcpCtl(TCP_OP_DESTROY, id, null);
    }
    const parent = this._adoptedParent;
    this._adoptedParent = null;
    if (parent) {
      parent._tlsForward = null;
      if (!parent.destroyed) {
        parent.destroy();
      }
    }
    const tlsChild = this._tlsForward;
    this._tlsForward = null;
    if (tlsChild && !tlsChild.destroyed) {
      tlsChild._adoptedParent = null;
      tlsChild.destroy(err);
    }
    callback(err);
  }

  resetAndDestroy() {
    return this.destroy();
  }

  destroySoon() {
    if (this.writable) this.end();
    if (this.writableFinished) this.destroy();
    else this.once('finish', () => this.destroy());
    return this;
  }
}

export function createConnection(...args) {
  const normalized = _normalizeArgs(args);
  const options = normalized[0] || {};
  const socket = new Socket(options);
  return socket.connect(normalized);
}

export const connect = createConnection;

export class Server extends EventEmitter {
  constructor(options, connectionListener) {
    super();
    if (typeof options === 'function') {
      connectionListener = options;
    }
    if (typeof connectionListener === 'function') {
      this.on('connection', connectionListener);
    }
    this.listening = false;
    this.maxConnections = undefined;
  }

  listen(...args) {
    const err = makeSysError('ENOTSUP', 'listen ENOTSUP: virtual TCP servers are not supported', 'listen');
    nextTick(() => this.emit('error', err));
    return this;
  }

  address() { return null; }

  close(cb) {
    this.listening = false;
    if (typeof cb === 'function') nextTick(cb);
    return this;
  }

  getConnections(cb) {
    if (typeof cb === 'function') nextTick(() => cb(null, 0));
  }

  ref() { return this; }
  unref() { return this; }
}

export function createServer(options, connectionListener) {
  return new Server(options, connectionListener);
}

export class SocketAddress {
  constructor(options = {}) {
    const address = options.address ?? (options.family === 'ipv6' ? '::' : '127.0.0.1');
    const family = options.family ? String(options.family).toLowerCase() : (isIPv6(address) ? 'ipv6' : 'ipv4');
    const port = options.port ?? 0;
    const flowlabel = options.flowlabel ?? 0;
    if (family !== 'ipv4' && family !== 'ipv6') {
      throw makeNodeError(TypeError, 'ERR_INVALID_ARG_VALUE', `Invalid family: ${family}`);
    }
    if ((family === 'ipv4' && !isIPv4(address)) || (family === 'ipv6' && !isIPv6(address))) {
      throw makeNodeError(TypeError, 'ERR_INVALID_ADDRESS', `Invalid IP address: ${address}`);
    }
    if (!Number.isInteger(port) || port < 0 || port > 65535) {
      throw ERR_OUT_OF_RANGE('options.port', '>= 0 and <= 65535', port);
    }
    this.address = address;
    this.family = family;
    this.port = port;
    this.flowlabel = flowlabel;
  }
}

export class BlockList {
  constructor() {
    this._rules = [];
  }
  addAddress(address, type = 'ipv4') {
    const addr = address instanceof SocketAddress ? address.address : String(address);
    this._rules.push({ kind: 'address', addr, type: String(type).toLowerCase() });
  }
  check(address, type = 'ipv4') {
    const addr = address instanceof SocketAddress ? address.address : String(address);
    const t = String(type).toLowerCase();
    for (let i = 0; i < this._rules.length; i++) {
      const r = this._rules[i];
      if (r.kind === 'address' && r.addr === addr && r.type === t) return true;
    }
    return false;
  }
  get rules() {
    return this._rules.map((r) => `Address: ${r.type.toUpperCase()} ${r.addr}`);
  }
}

let defaultAutoSelectFamily = true;
let defaultAutoSelectFamilyAttemptTimeout = 250;
export function getDefaultAutoSelectFamily() { return defaultAutoSelectFamily; }
export function setDefaultAutoSelectFamily(val) { defaultAutoSelectFamily = Boolean(val); }
export function getDefaultAutoSelectFamilyAttemptTimeout() { return defaultAutoSelectFamilyAttemptTimeout; }
export function setDefaultAutoSelectFamilyAttemptTimeout(val) { defaultAutoSelectFamilyAttemptTimeout = Number(val); }

export const Stream = Socket;

// Private internal hooks for node:tls (never part of public exports).
core.netInternal = {
  kConnectTls,
  kAdoptSocket,
  kTcpId,
};

const netExports = {
  Socket,
  Stream,
  Server,
  SocketAddress,
  BlockList,
  connect,
  createConnection,
  createServer,
  isIP,
  isIPv4,
  isIPv6,
  _normalizeArgs,
  getDefaultAutoSelectFamily,
  setDefaultAutoSelectFamily,
  getDefaultAutoSelectFamilyAttemptTimeout,
  setDefaultAutoSelectFamilyAttemptTimeout,
};

export default netExports;
