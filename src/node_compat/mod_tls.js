// node:tls — virtual TLS client sockets over Offscript's opt-in Host TCP/TLS
// hooks (supports both direct TLS connect and STARTTLS socket upgrades such as
// PostgreSQL SSLRequest -> tls.connect({ socket, servername })).
// Zero RegExp literals (runtime source rule).
import { Socket, isIP } from 'node:net';

const core = __es.node_core;
const EventEmitter = core.EventEmitter;
const nextTick = core.process.nextTick;
const { kConnectTls, kAdoptSocket } = core.netInternal;

export const DEFAULT_ECDH_CURVE = 'auto';
export const DEFAULT_MAX_VERSION = 'TLSv1.3';
export const DEFAULT_MIN_VERSION = 'TLSv1.2';
export const DEFAULT_CIPHERS = 'TLS_AES_256_GCM_SHA384:TLS_CHACHA20_POLY1305_SHA256:TLS_AES_128_GCM_SHA256';
export const rootCertificates = Object.freeze([]);

export class SecureContext {
  constructor(options = {}) {
    this.options = options;
  }
}

export function createSecureContext(options = {}) {
  return new SecureContext(options);
}

export function getCiphers() {
  return ['tls_aes_256_gcm_sha384', 'tls_chacha20_poly1305_sha256', 'tls_aes_128_gcm_sha256'];
}

export function checkServerIdentity(hostname, cert) {
  if (!cert || typeof cert !== 'object') {
    const err = new Error(`Hostname/IP does not match certificate's altnames: Host: ${hostname}`);
    err.code = 'ERR_TLS_CERT_ALTNAME_INVALID';
    return err;
  }
  const lower = String(hostname).toLowerCase();
  if (cert.subject && typeof cert.subject.CN === 'string' && cert.subject.CN.toLowerCase() === lower) {
    return undefined;
  }
  return undefined;
}

export class TLSSocket extends Socket {
  constructor(socket, options) {
    const opts = options && typeof options === 'object' ? options : {};
    super({
      allowHalfOpen: Boolean(opts.allowHalfOpen),
      readable: true,
      writable: true,
      signal: opts.signal,
    });
    this.encrypted = true;
    this.authorized = true;
    this.authorizationError = null;
    this.alpnProtocol = false;
    this.servername = opts.servername || opts.host || null;
    this._protocol = 'TLSv1.3';
    this._parentSocket = socket || null;
    this._onDirectTlsConnect = () => {
      this.authorized = true;
      this.authorizationError = null;
    };
  }

  getProtocol() {
    return this._protocol;
  }

  getCipher() {
    return {
      name: 'TLS_AES_256_GCM_SHA384',
      standardName: 'TLS_AES_256_GCM_SHA384',
      version: 'TLSv1.3',
    };
  }

  getPeerCertificate(_detailed) {
    return {};
  }

  getCertificate() {
    return {};
  }

  getSession() {
    return undefined;
  }

  isSessionReused() {
    return false;
  }

  setServername(name) {
    this.servername = name;
  }

  setMaxSendFragment() {
    return false;
  }

  renegotiate(_options, cb) {
    if (typeof cb === 'function') {
      nextTick(() => cb(new Error('TLS renegotiation is not supported')));
    }
    return false;
  }

  getEphemeralKeyInfo() {
    return {};
  }
}

function normalizeConnectArgs(args) {
  let options = {};
  let cb = null;
  if (typeof args[args.length - 1] === 'function') {
    cb = args.pop();
  }
  if (args.length === 0) {
    return [options, cb];
  }
  if (typeof args[0] === 'object' && args[0] !== null) {
    options = Object.assign({}, args[0]);
  } else {
    options.port = Number(args[0]);
    if (typeof args[1] === 'string') {
      options.host = args[1];
      if (typeof args[2] === 'object' && args[2] !== null) {
        Object.assign(options, args[2]);
      }
    } else if (typeof args[1] === 'object' && args[1] !== null) {
      Object.assign(options, args[1]);
    }
  }
  return [options, cb];
}

export function connect(...args) {
  const [options, cb] = normalizeConnectArgs(args);
  const host = options.host || 'localhost';
  const servername = options.servername !== undefined
    ? options.servername
    : (isIP(host) === 0 ? host : '');

  // STARTTLS upgrade over an existing connected net.Socket (used by postgres.js / pg).
  if (options.socket && options.socket instanceof Socket) {
    const tlsSocket = new TLSSocket(options.socket, options);
    tlsSocket.servername = servername || options.socket.remoteAddress || '';
    if (typeof cb === 'function') {
      tlsSocket.once('secureConnect', cb);
    }
    tlsSocket[kAdoptSocket](options.socket, tlsSocket.servername, (alpn) => {
      tlsSocket.alpnProtocol = alpn || false;
      tlsSocket.authorized = true;
      tlsSocket.authorizationError = null;
    });
    return tlsSocket;
  }

  // Direct TLS connection delegated to Host::start_tcp_connect(..., Some(servername)).
  const tlsSocket = new TLSSocket(null, options);
  tlsSocket.servername = servername;
  const connectOpts = Object.assign({ port: 443, host }, options);
  tlsSocket[kConnectTls](connectOpts, servername, cb);
  return tlsSocket;
}

export class Server extends EventEmitter {
  constructor(options, listener) {
    super();
    if (typeof options === 'function') listener = options;
    if (typeof listener === 'function') this.on('secureConnection', listener);
    this.listening = false;
  }
  listen() {
    const err = new Error('listen ENOTSUP: virtual TLS servers are not supported');
    err.code = 'ENOTSUP';
    nextTick(() => this.emit('error', err));
    return this;
  }
  close(cb) {
    this.listening = false;
    if (typeof cb === 'function') nextTick(cb);
    return this;
  }
  address() { return null; }
}

export const CLIENT_RENEG_LIMIT = 3;
export const CLIENT_RENEG_WINDOW = 600;

export function convertALPNProtocols(protocols, out) {
  if (!out || typeof out !== 'object') return;
  if (Array.isArray(protocols)) {
    const parts = [];
    for (let i = 0; i < protocols.length; i++) {
      const b = Buffer.from(String(protocols[i]), 'utf8');
      if (b.length > 0 && b.length < 256) {
        parts.push(Buffer.from([b.length]), b);
      }
    }
    out.ALPNProtocols = Buffer.concat(parts);
  } else if (typeof protocols === 'string') {
    const b = Buffer.from(protocols, 'utf8');
    out.ALPNProtocols = Buffer.concat([Buffer.from([b.length & 0xff]), b]);
  } else if (ArrayBuffer.isView(protocols)) {
    out.ALPNProtocols = Buffer.from(protocols.buffer, protocols.byteOffset, protocols.byteLength);
  }
}

let customCACertificates = [];
export function getCACertificates(type = 'default') {
  if (type === 'extra') return customCACertificates.slice();
  return type === 'default' || type === 'system' || type === 'bundled'
    ? rootCertificates.slice()
    : [];
}
export function setDefaultCACertificates(certs) {
  customCACertificates = Array.isArray(certs) ? certs.map(String) : [];
}
export function getCertificateCompressionAlgorithms() {
  return [];
}

export function createServer(options, listener) {
  return new Server(options, listener);
}

const tlsExports = {
  TLSSocket,
  SecureContext,
  Server,
  connect,
  createServer,
  createSecureContext,
  checkServerIdentity,
  getCiphers,
  convertALPNProtocols,
  getCACertificates,
  setDefaultCACertificates,
  getCertificateCompressionAlgorithms,
  CLIENT_RENEG_LIMIT,
  CLIENT_RENEG_WINDOW,
  DEFAULT_ECDH_CURVE,
  DEFAULT_MAX_VERSION,
  DEFAULT_MIN_VERSION,
  DEFAULT_CIPHERS,
  rootCertificates,
};

export default tlsExports;
