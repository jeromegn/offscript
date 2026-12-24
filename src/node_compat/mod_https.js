// node:https — node:http with HTTPS defaults. Requests go through the
// runtime's fetch(), so TLS (certificates, ciphers, SNI) belongs to the host
// transport. Server credentials are passed to the native listener on listen().
import {
  Agent as HttpAgent, ClientRequest, Server as HttpServer,
} from 'node:http';
import { URL, urlToHttpOptions } from 'node:url';
import { EventEmitter } from 'node:events';

class Agent extends HttpAgent {
  constructor(options) {
    super(options);
    this.defaultPort = 443;
    this.protocol = 'https:';
    this.maxCachedSessions = this.options.maxCachedSessions;
    if (this.maxCachedSessions === undefined) this.maxCachedSessions = 100;
    this._sessionCache = { map: {}, list: [] };
  }

  getName(options = {}) {
    let name = super.getName(options);
    name += ':';
    if (options.ca) name += options.ca;
    name += ':';
    if (options.cert) name += options.cert;
    name += ':';
    if (options.clientCertEngine) name += options.clientCertEngine;
    name += ':';
    if (options.ciphers) name += options.ciphers;
    name += ':';
    if (options.key) name += options.key;
    name += ':';
    if (options.pfx) name += options.pfx;
    name += ':';
    if (options.rejectUnauthorized !== undefined) name += options.rejectUnauthorized;
    name += ':';
    if (options.servername && options.servername !== options.host) name += options.servername;
    name += ':';
    if (options.minVersion) name += options.minVersion;
    name += ':';
    if (options.maxVersion) name += options.maxVersion;
    name += ':';
    if (options.secureProtocol) name += options.secureProtocol;
    name += ':';
    if (options.crl) name += options.crl;
    name += ':';
    if (options.honorCipherOrder !== undefined) name += options.honorCipherOrder;
    name += ':';
    if (options.ecdhCurve) name += options.ecdhCurve;
    name += ':';
    if (options.dhparam) name += options.dhparam;
    name += ':';
    if (options.secureOptions !== undefined) name += options.secureOptions;
    name += ':';
    if (options.sessionIdContext) name += options.sessionIdContext;
    name += ':';
    if (options.sigalgs) name += JSON.stringify(options.sigalgs);
    name += ':';
    if (options.privateKeyIdentifier) name += options.privateKeyIdentifier;
    name += ':';
    if (options.privateKeyEngine) name += options.privateKeyEngine;
    return name;
  }
}

let defaultHttpsAgent = new Agent({ keepAlive: true, scheduling: 'lifo', timeout: 5000 });
export { defaultHttpsAgent as globalAgent };

// As in Node.js, an HTTPS server is not an http.Server (it is a tls.Server):
// it shares http.Server's behavior without inheriting from it.
class Server extends EventEmitter {
  constructor(options, requestListener) {
    if (typeof options === 'function') {
      requestListener = options;
      options = {};
    }
    const self = Reflect.construct(HttpServer, [options, requestListener], new.target);
    self.encrypted = true;
    Object.defineProperty(self, '_tlsOptions', { value: options || {}, configurable: true });
    return self;
  }

  // Requests handed to an HTTPS server arrived over TLS.
  handleFetch(request, info) {
    if (info === undefined || info === null) info = { encrypted: true };
    else if (info.encrypted === undefined) info = { ...info, encrypted: true };
    return HttpServer.prototype.handleFetch.call(this, request, info);
  }
}
for (const key of Reflect.ownKeys(HttpServer.prototype)) {
  if (key === 'constructor' || Object.prototype.hasOwnProperty.call(Server.prototype, key)) continue;
  Object.defineProperty(Server.prototype, key, Object.getOwnPropertyDescriptor(HttpServer.prototype, key));
}

function createServer(opts, requestListener) {
  return new Server(opts, requestListener);
}

function isURL(value) {
  return value != null && typeof value === 'object' && typeof value.href === 'string' &&
    !!value.protocol && value.auth === undefined && value.path === undefined;
}

// https.request(url[, options][, callback]) / https.request(options[, callback])
function request(...args) {
  let options = {};
  if (typeof args[0] === 'string') {
    options = urlToHttpOptions(new URL(args.shift()));
  } else if (isURL(args[0])) {
    options = urlToHttpOptions(args.shift());
  }
  if (args[0] && typeof args[0] !== 'function') {
    Object.assign(options, args.shift());
  }
  options._defaultAgent = defaultHttpsAgent;
  args.unshift(options);
  return new ClientRequest(args[0], args[1], args[2]);
}

function get(input, options, cb) {
  const req = request(input, options, cb);
  req.end();
  return req;
}

const httpsObj = { Agent, Server, createServer, get, request };
Object.defineProperty(httpsObj, 'globalAgent', {
  __proto__: null,
  configurable: true,
  enumerable: true,
  get() { return defaultHttpsAgent; },
  set(value) { defaultHttpsAgent = value; },
});

export default httpsObj;
export { Agent, Server, createServer, request, get };
