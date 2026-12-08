// node:dns — virtual DNS lookup over Offscript's opt-in Host::dns_lookup hook.
// Literal IPv4/IPv6 addresses resolve in JS without calling the host.
// Zero RegExp literals (runtime source rule).
import { isIP } from 'node:net';

const core = __es.node_core;
const { ERR_INVALID_ARG_TYPE, ERR_INVALID_ARG_VALUE } = core.errors;
const nextTick = core.process.nextTick;
const encoder = new TextEncoder();
const decoder = new TextDecoder();

const hostIoBind = typeof __es.node_io_bind === 'function' ? __es.node_io_bind : null;
const hostFsCall = typeof __es.node_fs_call === 'function' ? __es.node_fs_call : null;
const hostLastError = typeof __es.node_last_error === 'function' ? __es.node_last_error : () => null;
const FS_OP_DNS_LOOKUP = 20;

if (hostIoBind) hostIoBind(new Uint8Array(0));

export const ADDRCONFIG = 1024;
export const V4MAPPED = 2048;
export const ALL = 16;

export const NODATA = 'ENODATA';
export const FORMERR = 'EFORMERR';
export const SERVFAIL = 'ESERVFAIL';
export const NOTFOUND = 'ENOTFOUND';
export const NOTIMP = 'ENOTIMP';
export const REFUSED = 'EREFUSED';
export const BADQUERY = 'EBADQUERY';
export const BADNAME = 'EBADNAME';
export const BADFAMILY = 'EBADFAMILY';
export const BADRESP = 'EBADRESP';
export const CONNREFUSED = 'ECONNREFUSED';
export const TIMEOUT = 'ETIMEOUT';
export const EOF = 'EOF';
export const FILE = 'EFILE';
export const NOMEM = 'ENOMEM';
export const DESTRUCTION = 'EDESTRUCTION';
export const BADSTR = 'EBADSTR';
export const BADFLAGS = 'EBADFLAGS';
export const NONAME = 'ENONAME';
export const BADHINTS = 'EBADHINTS';
export const NOTINITIALIZED = 'ENOTINITIALIZED';
export const LOADIPHLPAPI = 'ELOADIPHLPAPI';
export const ADDRGETNETWORKPARAMS = 'EADDRGETNETWORKPARAMS';
export const CANCELLED = 'ECANCELLED';

let defaultResultOrder = 'verbatim';
let configuredServers = [];

export function getDefaultResultOrder() { return defaultResultOrder; }
export function setDefaultResultOrder(order) {
  if (order !== 'ipv4first' && order !== 'ipv6first' && order !== 'verbatim') {
    throw ERR_INVALID_ARG_VALUE('dnsOrder', order);
  }
  defaultResultOrder = order;
}

export function getServers() { return configuredServers.slice(); }
export function setServers(servers) {
  if (!Array.isArray(servers)) throw ERR_INVALID_ARG_TYPE('servers', 'Array', servers);
  configuredServers = servers.map(String);
}

function makeDnsError(code, message, hostname) {
  const err = new Error(message || `getaddrinfo ${code} ${hostname}`);
  err.code = code || 'ENOTFOUND';
  err.errno = err.code === 'ENOTFOUND' ? -3008 : -1;
  err.syscall = 'getaddrinfo';
  err.hostname = hostname;
  return err;
}

function parseOptions(options) {
  if (options === undefined || options === null) {
    return { family: 0, all: false };
  }
  if (typeof options === 'number') {
    if (options !== 0 && options !== 4 && options !== 6) {
      throw ERR_INVALID_ARG_VALUE('options', options);
    }
    return { family: options, all: false };
  }
  if (typeof options !== 'object') {
    throw ERR_INVALID_ARG_TYPE('options', ['integer', 'Object'], options);
  }
  let family = 0;
  if (options.family !== undefined) {
    if (options.family === 'IPv4') family = 4;
    else if (options.family === 'IPv6') family = 6;
    else if (options.family === 0 || options.family === 4 || options.family === 6) family = options.family;
    else throw ERR_INVALID_ARG_VALUE('options.family', options.family);
  }
  return { family, all: Boolean(options.all) };
}

function runLookupSync(hostname, opts) {
  if (typeof hostname !== 'string') {
    throw ERR_INVALID_ARG_TYPE('hostname', 'string', hostname);
  }
  if (!hostname) {
    return opts.all ? { ok: true, value: [] } : { ok: true, value: [null, opts.family || 4] };
  }
  const ipFamily = isIP(hostname);
  if (ipFamily !== 0) {
    if (opts.family !== 0 && opts.family !== ipFamily) {
      return { ok: false, error: makeDnsError('ENOTFOUND', `getaddrinfo ENOTFOUND ${hostname}`, hostname) };
    }
    return opts.all
      ? { ok: true, value: [{ address: hostname, family: ipFamily }] }
      : { ok: true, value: [hostname, ipFamily] };
  }
  if (!hostFsCall) {
    return { ok: false, error: makeDnsError('ENOTFOUND', `getaddrinfo ENOTFOUND ${hostname}`, hostname) };
  }
  const meta = encoder.encode(JSON.stringify([hostname, opts.family]));
  const res = hostFsCall(FS_OP_DNS_LOOKUP, meta, null);
  if (typeof res === 'number' && res < 0) {
    const raw = hostLastError();
    let code = 'ENOTFOUND';
    let msg = `getaddrinfo ENOTFOUND ${hostname}`;
    if (typeof raw === 'string' && raw.length > 0) {
      const nl = raw.indexOf('\n');
      if (nl !== -1) {
        code = raw.slice(0, nl);
        msg = raw.slice(nl + 1);
      } else {
        msg = raw;
      }
    }
    return { ok: false, error: makeDnsError(code, msg, hostname) };
  }
  const pairs = JSON.parse(decoder.decode(res));
  if (!Array.isArray(pairs) || pairs.length === 0) {
    return { ok: false, error: makeDnsError('ENOTFOUND', `getaddrinfo ENOTFOUND ${hostname}`, hostname) };
  }
  const records = pairs.map(([address, family]) => ({ address, family }));
  if (opts.all) {
    return { ok: true, value: records };
  }
  return { ok: true, value: [records[0].address, records[0].family] };
}

export function lookup(hostname, options, callback) {
  if (typeof options === 'function') {
    callback = options;
    options = undefined;
  }
  if (typeof callback !== 'function') {
    throw ERR_INVALID_ARG_TYPE('callback', 'function', callback);
  }
  const opts = parseOptions(options);
  const result = runLookupSync(hostname, opts);
  nextTick(() => {
    if (!result.ok) {
      callback(result.error);
    } else if (opts.all) {
      callback(null, result.value);
    } else {
      callback(null, result.value[0], result.value[1]);
    }
  });
}

function lookupPromise(hostname, options) {
  return new Promise((resolve, reject) => {
    const opts = parseOptions(options);
    const result = runLookupSync(hostname, opts);
    nextTick(() => {
      if (!result.ok) {
        reject(result.error);
      } else if (opts.all) {
        resolve(result.value);
      } else {
        resolve({ address: result.value[0], family: result.value[1] });
      }
    });
  });
}

Object.defineProperty(lookup, Symbol.for('nodejs.util.promisify.custom'), {
  value: lookupPromise,
  configurable: true,
});

function makeResolveFn(family) {
  return function resolveHost(hostname, options, callback) {
    if (typeof options === 'function') {
      callback = options;
      options = undefined;
    }
    if (typeof callback !== 'function') {
      throw ERR_INVALID_ARG_TYPE('callback', 'function', callback);
    }
    lookup(hostname, { family, all: true }, (err, records) => {
      if (err) return callback(err);
      callback(null, records.map((r) => r.address));
    });
  };
}

export const resolve4 = makeResolveFn(4);
export const resolve6 = makeResolveFn(6);
export function resolve(hostname, rrtype, callback) {
  if (typeof rrtype === 'function') {
    callback = rrtype;
    rrtype = 'A';
  }
  if (rrtype === 'AAAA') return resolve6(hostname, callback);
  return resolve4(hostname, callback);
}

function makeUnsupportedResolve(syscall) {
  return function unsupportedResolve(hostname, callback) {
    if (typeof callback !== 'function') {
      throw ERR_INVALID_ARG_TYPE('callback', 'function', callback);
    }
    const err = makeDnsError(NOTIMP, syscall, String(hostname));
    nextTick(() => callback(err));
  };
}

function makeUnsupportedResolvePromise(syscall) {
  return function unsupportedResolvePromise(hostname) {
    return Promise.reject(makeDnsError(NOTIMP, syscall, String(hostname)));
  };
}

export const resolveAny = makeUnsupportedResolve('queryAny');
export const resolveCaa = makeUnsupportedResolve('queryCaa');
export const resolveCname = makeUnsupportedResolve('queryCname');
export const resolveMx = makeUnsupportedResolve('queryMx');
export const resolveNaptr = makeUnsupportedResolve('queryNaptr');
export const resolveNs = makeUnsupportedResolve('queryNs');
export const resolvePtr = makeUnsupportedResolve('queryPtr');
export const resolveSoa = makeUnsupportedResolve('querySoa');
export const resolveSrv = makeUnsupportedResolve('querySrv');
export const resolveTlsa = makeUnsupportedResolve('queryTlsa');
export const resolveTxt = makeUnsupportedResolve('queryTxt');
export const reverse = makeUnsupportedResolve('getHostByAddr');

export function lookupService(address, port, callback) {
  if (typeof callback !== 'function') {
    throw ERR_INVALID_ARG_TYPE('callback', 'function', callback);
  }
  const err = makeDnsError(NOTIMP, 'getnameinfo', String(address));
  nextTick(() => callback(err));
}

export class Resolver {
  constructor() {
    this._servers = getServers();
  }
  getServers() { return this._servers.slice(); }
  setServers(servers) { this._servers = Array.from(servers, String); }
  resolve(hostname, rrtype, cb) { return resolve(hostname, rrtype, cb); }
  resolve4(hostname, opts, cb) { return resolve4(hostname, opts, cb); }
  resolve6(hostname, opts, cb) { return resolve6(hostname, opts, cb); }
  resolveAny(hostname, cb) { return resolveAny(hostname, cb); }
  resolveCaa(hostname, cb) { return resolveCaa(hostname, cb); }
  resolveCname(hostname, cb) { return resolveCname(hostname, cb); }
  resolveMx(hostname, cb) { return resolveMx(hostname, cb); }
  resolveNaptr(hostname, cb) { return resolveNaptr(hostname, cb); }
  resolveNs(hostname, cb) { return resolveNs(hostname, cb); }
  resolvePtr(hostname, cb) { return resolvePtr(hostname, cb); }
  resolveSoa(hostname, cb) { return resolveSoa(hostname, cb); }
  resolveSrv(hostname, cb) { return resolveSrv(hostname, cb); }
  resolveTlsa(hostname, cb) { return resolveTlsa(hostname, cb); }
  resolveTxt(hostname, cb) { return resolveTxt(hostname, cb); }
  reverse(ip, cb) { return reverse(ip, cb); }
  cancel() {}
}

class PromisesResolver {
  constructor() {
    this._servers = getServers();
  }
  getServers() { return this._servers.slice(); }
  setServers(servers) { this._servers = Array.from(servers, String); }
  async resolve(hostname, rrtype = 'A') {
    const family = rrtype === 'AAAA' ? 6 : 4;
    const records = await lookupPromise(hostname, { family, all: true });
    return records.map((r) => r.address);
  }
  async resolve4(hostname) {
    const records = await lookupPromise(hostname, { family: 4, all: true });
    return records.map((r) => r.address);
  }
  async resolve6(hostname) {
    const records = await lookupPromise(hostname, { family: 6, all: true });
    return records.map((r) => r.address);
  }
  resolveAny(hostname) { return promises.resolveAny(hostname); }
  resolveCaa(hostname) { return promises.resolveCaa(hostname); }
  resolveCname(hostname) { return promises.resolveCname(hostname); }
  resolveMx(hostname) { return promises.resolveMx(hostname); }
  resolveNaptr(hostname) { return promises.resolveNaptr(hostname); }
  resolveNs(hostname) { return promises.resolveNs(hostname); }
  resolvePtr(hostname) { return promises.resolvePtr(hostname); }
  resolveSoa(hostname) { return promises.resolveSoa(hostname); }
  resolveSrv(hostname) { return promises.resolveSrv(hostname); }
  resolveTlsa(hostname) { return promises.resolveTlsa(hostname); }
  resolveTxt(hostname) { return promises.resolveTxt(hostname); }
  reverse(ip) { return promises.reverse(ip); }
  cancel() {}
}

export const promises = {
  lookup: lookupPromise,
  async lookupService(address, _port) {
    throw makeDnsError(NOTIMP, 'getnameinfo', String(address));
  },
  async resolve(hostname, rrtype = 'A') {
    const family = rrtype === 'AAAA' ? 6 : 4;
    const records = await lookupPromise(hostname, { family, all: true });
    return records.map((r) => r.address);
  },
  async resolve4(hostname) {
    const records = await lookupPromise(hostname, { family: 4, all: true });
    return records.map((r) => r.address);
  },
  async resolve6(hostname) {
    const records = await lookupPromise(hostname, { family: 6, all: true });
    return records.map((r) => r.address);
  },
  resolveAny: makeUnsupportedResolvePromise('queryAny'),
  resolveCaa: makeUnsupportedResolvePromise('queryCaa'),
  resolveCname: makeUnsupportedResolvePromise('queryCname'),
  resolveMx: makeUnsupportedResolvePromise('queryMx'),
  resolveNaptr: makeUnsupportedResolvePromise('queryNaptr'),
  resolveNs: makeUnsupportedResolvePromise('queryNs'),
  resolvePtr: makeUnsupportedResolvePromise('queryPtr'),
  resolveSoa: makeUnsupportedResolvePromise('querySoa'),
  resolveSrv: makeUnsupportedResolvePromise('querySrv'),
  resolveTlsa: makeUnsupportedResolvePromise('queryTlsa'),
  resolveTxt: makeUnsupportedResolvePromise('queryTxt'),
  reverse: makeUnsupportedResolvePromise('getHostByAddr'),
  Resolver: PromisesResolver,
  getServers,
  setServers,
  getDefaultResultOrder,
  setDefaultResultOrder,
  ADDRCONFIG,
  V4MAPPED,
  ALL,
  NODATA, FORMERR, SERVFAIL, NOTFOUND, NOTIMP, REFUSED, BADQUERY, BADNAME,
  BADFAMILY, BADRESP, CONNREFUSED, TIMEOUT, EOF, FILE, NOMEM, DESTRUCTION,
  BADSTR, BADFLAGS, NONAME, BADHINTS, NOTINITIALIZED, LOADIPHLPAPI,
  ADDRGETNETWORKPARAMS, CANCELLED,
};

const dnsExports = {
  lookup,
  lookupService,
  resolve,
  resolve4,
  resolve6,
  resolveAny,
  resolveCaa,
  resolveCname,
  resolveMx,
  resolveNaptr,
  resolveNs,
  resolvePtr,
  resolveSoa,
  resolveSrv,
  resolveTlsa,
  resolveTxt,
  reverse,
  Resolver,
  promises,
  getServers,
  setServers,
  getDefaultResultOrder,
  setDefaultResultOrder,
  ADDRCONFIG,
  V4MAPPED,
  ALL,
  NODATA, FORMERR, SERVFAIL, NOTFOUND, NOTIMP, REFUSED, BADQUERY, BADNAME,
  BADFAMILY, BADRESP, CONNREFUSED, TIMEOUT, EOF, FILE, NOMEM, DESTRUCTION,
  BADSTR, BADFLAGS, NONAME, BADHINTS, NOTINITIALIZED, LOADIPHLPAPI,
  ADDRGETNETWORKPARAMS, CANCELLED,
};

export default dnsExports;
