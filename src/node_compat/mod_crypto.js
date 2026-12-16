// node:crypto — hashes, HMAC, KDFs, ciphers, keys and signatures over the
// host's pure-Rust engine (src/node_compat/crypto_host.rs, backed by
// crates/crypto-host/node_crypto.rs).
//
// Host bridge (`__es`):
// - node_crypto_bind(u8): lets the host learn the runtime's byte-array type.
// - node_crypto_call(op, handle, meta, a, b): `meta`, `a`, `b` are Uint8Arrays
//   or null. Returns an opaque handle, a fresh Uint8Array, a number (`>= 0`:
//   an integer or boolean; `< 0`: an error, read with node_last_error() as
//   "CODE\nmessage") or null.
// Handles hold host state (hash, HMAC, cipher or key); a digest or a cipher's
// final() frees theirs at once, the rest are freed when collected.
//
// Asynchronous forms (pbkdf2, scrypt, hkdf, generateKeyPair, ...) compute on
// the calling thread and deliver the result from a later task, like a
// completed thread-pool job.
//
// No RegExp literals here: a whole program's feature analysis must not link
// the RegExp engine for this module.
import { StringDecoder } from 'node:string_decoder';

const core = __es.node_core;
const Buffer = core.Buffer;
const FastBuffer = core.FastBuffer;
const EventEmitter = core.EventEmitter;
const { makeNodeError, ERR_INVALID_ARG_TYPE, ERR_OUT_OF_RANGE, ERR_INVALID_ARG_VALUE } = core.errors;
const { validateFunction, validateString, validateObject, validateInteger, validateBoolean, validateNumber } =
  core.validators;
const nextTick = core.process.nextTick;
const kMaxLength = core.buffer.kMaxLength;

const U8 = Uint8Array;
const isView = ArrayBuffer.isView;
const SAB = typeof SharedArrayBuffer === 'function' ? SharedArrayBuffer : null;
const ObjectDefineProperty = Object.defineProperty;
const ObjectGetOwnPropertyDescriptor = Object.getOwnPropertyDescriptor;
const ReflectApply = Reflect.apply;
const NumberIsSafeInteger = Number.isSafeInteger;
const defer = typeof setImmediate === 'function' ? setImmediate : (fn, ...args) => nextTick(fn, ...args);
const kInt32Max = 2147483647;
const kUint32Max = 4294967295;

// ---------------------------------------------------------------------------
// Host bridge.

const OP_HASH_CREATE = 1, OP_HASH_UPDATE = 2, OP_HASH_DIGEST = 3, OP_HASH_COPY = 4, OP_HASH_ONESHOT = 5,
  OP_HMAC_CREATE = 6, OP_HMAC_UPDATE = 7, OP_HMAC_DIGEST = 8, OP_RANDOM_BYTES = 9,
  OP_TIMING_SAFE_EQUAL = 10, OP_PBKDF2 = 11, OP_SCRYPT = 12, OP_HKDF = 13, OP_CIPHER_CREATE = 14,
  OP_CIPHER_UPDATE = 15, OP_CIPHER_FINAL = 16, OP_CIPHER_SET_AAD = 17, OP_CIPHER_SET_AUTH_TAG = 18,
  OP_CIPHER_GET_AUTH_TAG = 19, OP_CIPHER_SET_AUTO_PADDING = 20, OP_KEY_SECRET = 21, OP_KEY_PUBLIC = 22,
  OP_KEY_PRIVATE = 23, OP_KEY_INFO = 24, OP_KEY_EXPORT = 25, OP_KEY_GENERATE_PAIR = 26, OP_SIGN = 27,
  OP_VERIFY = 28, OP_DIFFIE_HELLMAN = 29, OP_LIST = 30, OP_RELEASE = 31, OP_PUBLIC_ENCRYPT = 32,
  OP_PRIVATE_DECRYPT = 33, OP_PRIVATE_ENCRYPT = 34, OP_PUBLIC_DECRYPT = 35, OP_CIPHER_INFO = 36,
  OP_ARGON2 = 37;

// Largest output of one host call (node_crypto.rs MAX_OUTPUT_BYTES).
const kHostMaxOutput = 64 * 1024 * 1024;

const hostCall = typeof __es.node_crypto_call === 'function' ? __es.node_crypto_call : null;
const hostLastError = typeof __es.node_last_error === 'function' ? __es.node_last_error : () => null;
const nativeUUID = typeof __es.node_crypto_uuid === 'function' ? __es.node_crypto_uuid : null;
const hostKeyRaw = typeof __es.node_crypto_key_raw === 'function' ? __es.node_crypto_key_raw : null;
const hostKeyDer = typeof __es.node_crypto_key_der === 'function' ? __es.node_crypto_key_der : null;

// A CryptoKey itself: CryptoKey.prototype.type checks the internal slots, so
// neither a Proxy (no trap runs) nor an object inheriting the prototype passes.
const cryptoKeyType = typeof globalThis.CryptoKey === 'function'
  ? ObjectGetOwnPropertyDescriptor(globalThis.CryptoKey.prototype, 'type')?.get : undefined;
function isCryptoKeyValue(value) {
  if (cryptoKeyType === undefined || value === null || typeof value !== 'object') return false;
  try {
    ReflectApply(cryptoKeyType, value, []);
    return true;
  } catch {
    return false;
  }
}
const kEmpty = new U8(0);
if (typeof __es.node_crypto_bind === 'function') __es.node_crypto_bind(kEmpty);

// Node.js error classes by code; others are plain Errors.
const kTypeErrorCodes = new Set([
  'ERR_CRYPTO_INVALID_DIGEST', 'ERR_INVALID_ARG_VALUE', 'ERR_INVALID_ARG_TYPE',
  'ERR_CRYPTO_INVALID_KEY_OBJECT_TYPE', 'ERR_CRYPTO_INVALID_AUTH_TAG', 'ERR_CRYPTO_INVALID_IV',
  'ERR_CRYPTO_INVALID_CURVE', 'ERR_CRYPTO_INVALID_JWK', 'ERR_MISSING_PASSPHRASE',
  'ERR_CRYPTO_JWK_UNSUPPORTED_KEY_TYPE',
]);
const kRangeErrorCodes = new Set([
  'ERR_OUT_OF_RANGE', 'ERR_CRYPTO_INVALID_KEYLEN', 'ERR_CRYPTO_TIMING_SAFE_EQUAL_LENGTH',
  'ERR_CRYPTO_INVALID_SCRYPT_PARAMS',
]);

function codedError(code, message) {
  // Node.js reports a failed AEAD tag check and an unknown hash (the host's
  // only ERR_OSSL_EVP_UNSUPPORTED) as plain Errors without a code.
  if (code === 'ERR_CRYPTO_AUTH_FAILED' || code === 'ERR_OSSL_EVP_UNSUPPORTED') return new Error(message);
  if (code.startsWith('ERR_OSSL_')) {
    const error = new Error(message);
    error.code = code;
    return error;
  }
  const Base = kTypeErrorCodes.has(code) ? TypeError : kRangeErrorCodes.has(code) ? RangeError : Error;
  return makeNodeError(Base, code, message);
}

function hostError() {
  const raw = hostLastError();
  if (typeof raw !== 'string') return codedError('ERR_CRYPTO_OPERATION_FAILED', 'node:crypto operation failed');
  const at = raw.indexOf('\n');
  if (at < 0) return codedError('ERR_CRYPTO_OPERATION_FAILED', raw);
  return codedError(raw.slice(0, at), raw.slice(at + 1));
}

function call(op, handle, meta, a, b) {
  if (hostCall === null) {
    throw codedError('ERR_CRYPTO_UNAVAILABLE', 'node:crypto requires the web-crypto feature');
  }
  const result = hostCall(op, handle === undefined ? null : handle, meta, a, b);
  if (typeof result === 'number' && result < 0) throw hostError();
  return result;
}

// A Buffer over a host result, without copying.
function wrap(bytes) {
  return bytes instanceof FastBuffer ? bytes : new FastBuffer(bytes.buffer, bytes.byteOffset, bytes.byteLength);
}

function utf8(text) {
  return Buffer.from(text, 'utf8');
}

// Encoded names (digest and cipher names), bounded.
const nameCache = new Map();
function nameMeta(name) {
  let bytes = nameCache.get(name);
  if (bytes === undefined) {
    bytes = utf8(name);
    if (nameCache.size >= 64) nameCache.clear();
    nameCache.set(name, bytes);
  }
  return bytes;
}

function jsonMeta(value) {
  return utf8(JSON.stringify(value));
}

function fromJson(bytes) {
  return JSON.parse(wrap(bytes).toString('utf8'));
}

// ---------------------------------------------------------------------------
// Argument conversion.

const kBinaryLike = ['string', 'ArrayBuffer', 'Buffer', 'TypedArray', 'DataView'];
const kViewLike = ['string', 'Buffer', 'TypedArray', 'DataView'];

function isAnyArrayBuffer(value) {
  return value instanceof ArrayBuffer || (SAB !== null && value instanceof SAB);
}

// The host reads only unshared storage; a view over shared memory is copied.
function hostView(view) {
  if (SAB !== null && view.buffer instanceof SAB) return new U8(view);
  if (view instanceof U8) return view;
  return new U8(view.buffer, view.byteOffset, view.byteLength);
}

// string | ArrayBuffer | ArrayBufferView as a Uint8Array for the host.
function binary(value, name, encoding) {
  if (typeof value === 'string') return Buffer.from(value, encoding === undefined || encoding === 'buffer' ? 'utf8' : encoding);
  if (isView(value)) return hostView(value);
  if (isAnyArrayBuffer(value)) return hostView(new U8(value));
  throw ERR_INVALID_ARG_TYPE(name, kBinaryLike, value);
}

// string | ArrayBufferView (no bare ArrayBuffer), as Hash/Hmac/Cipher update.
function viewData(value, name, encoding) {
  if (typeof value === 'string') return Buffer.from(value, encoding === undefined || encoding === 'buffer' ? 'utf8' : encoding);
  if (isView(value)) return hostView(value);
  throw ERR_INVALID_ARG_TYPE(name, kViewLike, value);
}

function orNull(bytes) {
  return bytes.byteLength === 0 ? null : bytes;
}

function encodeOutput(buffer, encoding) {
  if (encoding === undefined || encoding === null || encoding === 'buffer') return buffer;
  return buffer.toString(encoding);
}

function validateInt32(value, name, min) {
  validateInteger(value, name, min, kInt32Max);
}

function validateUint32(value, name) {
  validateInteger(value, name, 0, kUint32Max);
}

function invalidKeyObjectType(actual, expected) {
  return makeNodeError(TypeError, 'ERR_CRYPTO_INVALID_KEY_OBJECT_TYPE',
    'Invalid key object type ' + actual + ', expected ' + expected + '.');
}

function invalidState(op) {
  return makeNodeError(Error, 'ERR_CRYPTO_INVALID_STATE', 'Invalid state for operation ' + op);
}

// Digest names: [normalized form, canonical name, output bytes]. Matching
// ignores ASCII case and '-', '_', '/', and accepts the RSA- prefix, like the
// host's HashAlgorithm::from_name.
const kDigests = [
  ['md5', 'md5', 16], ['sha1', 'sha1', 20], ['sha224', 'sha224', 28], ['sha2224', 'sha224', 28],
  ['sha256', 'sha256', 32], ['sha2256', 'sha256', 32], ['sha384', 'sha384', 48], ['sha2384', 'sha384', 48],
  ['sha512', 'sha512', 64], ['sha2512', 'sha512', 64], ['sha512224', 'sha512-224', 28],
  ['sha2512224', 'sha512-224', 28], ['sha512256', 'sha512-256', 32], ['sha2512256', 'sha512-256', 32],
  ['blake2b512', 'blake2b512', 64],
];
const digestCache = new Map();
function digestInfo(name) {
  let info = digestCache.get(name);
  if (info !== undefined) return info;
  let key = '';
  for (let i = 0; i < name.length; i++) {
    const c = name.charCodeAt(i);
    if (c === 45 || c === 95 || c === 47) continue; // - _ /
    key += c >= 65 && c <= 90 ? String.fromCharCode(c + 32) : name[i];
  }
  if (key.startsWith('rsa')) key = key.slice(3);
  // OpenSSL long names such as sha256WithRSAEncryption.
  if (key.endsWith('withrsaencryption')) key = key.slice(0, key.length - 17);
  info = null;
  for (let i = 0; i < kDigests.length; i++) {
    if (kDigests[i][0] === key) { info = kDigests[i]; break; }
  }
  if (digestCache.size >= 64) digestCache.clear();
  digestCache.set(name, info);
  return info;
}

// ---------------------------------------------------------------------------
// Minimal duplex stream core for Hash, Hmac, Cipheriv/Decipheriv, Sign and
// Verify: write()/end() feed `_streamTransform(chunk, encoding)` and, at the
// end, `_streamFlush()`; their output is readable through 'data', 'readable'
// and read(), and pipe() forwards it.

const kStream = Symbol('kStream');

function streamState(self) {
  let state = self[kStream];
  if (state === undefined) {
    state = {
      queue: [], ended: false, finished: false, endEmitted: false, flowing: null,
      scheduled: false, decoder: null, destroyed: false,
    };
    ObjectDefineProperty(self, kStream, { value: state, writable: true, configurable: true });
  }
  return state;
}

function streamPush(self, chunk) {
  if (chunk === null || chunk === undefined || chunk.length === 0) return;
  const state = streamState(self);
  const value = state.decoder !== null ? state.decoder.write(chunk) : chunk;
  if (value.length !== 0) state.queue.push(value);
  scheduleFlow(self);
}

function scheduleFlow(self) {
  const state = streamState(self);
  if (state.scheduled) return;
  state.scheduled = true;
  nextTick(flow, self);
}

function flow(self) {
  const state = self[kStream];
  state.scheduled = false;
  if (state.destroyed) return;
  if (state.flowing === true) {
    while (state.queue.length > 0 && state.flowing === true) self.emit('data', state.queue.shift());
  } else if (state.queue.length > 0) {
    self.emit('readable');
  }
  maybeEnd(self);
}

function maybeEnd(self) {
  const state = self[kStream];
  if (state.ended && state.queue.length === 0 && !state.endEmitted) {
    state.endEmitted = true;
    nextTick(emitEnd, self);
  }
}

function emitEnd(self) {
  self.emit('end');
}

function emitFinish(self) {
  self.emit('prefinish');
  self.emit('finish');
}

function emitError(self, error) {
  self.emit('error', error);
}

function streamFail(self, error, callback) {
  nextTick(emitError, self, error);
  if (typeof callback === 'function') nextTick(callback, error);
}

function installStream(proto) {
  const on = EventEmitter.prototype.on;
  proto.on = proto.addListener = function addListener(type, listener) {
    const result = on.call(this, type, listener);
    if (type === 'data' || type === 'readable') {
      const state = streamState(this);
      if (type === 'data' && state.flowing !== false) state.flowing = true;
      if (state.queue.length > 0 || state.ended) scheduleFlow(this);
    }
    return result;
  };
  proto.write = function write(chunk, encoding, callback) {
    if (typeof encoding === 'function') { callback = encoding; encoding = undefined; }
    const state = streamState(this);
    if (state.ended) {
      streamFail(this, makeNodeError(Error, 'ERR_STREAM_WRITE_AFTER_END', 'write after end'), callback);
      return false;
    }
    try {
      streamPush(this, this._streamTransform(chunk, encoding));
    } catch (error) {
      streamFail(this, error, callback);
      return false;
    }
    if (typeof callback === 'function') nextTick(callback, null);
    return true;
  };
  proto.end = function end(chunk, encoding, callback) {
    if (typeof chunk === 'function') { callback = chunk; chunk = undefined; encoding = undefined; }
    else if (typeof encoding === 'function') { callback = encoding; encoding = undefined; }
    const state = streamState(this);
    if (chunk !== undefined && chunk !== null && !state.ended) this.write(chunk, encoding);
    if (state.ended) {
      if (typeof callback === 'function') nextTick(callback, null);
      return this;
    }
    state.ended = true;
    try {
      streamPush(this, this._streamFlush());
    } catch (error) {
      streamFail(this, error, callback);
      return this;
    }
    if (state.decoder !== null) {
      const rest = state.decoder.end();
      if (rest.length !== 0) state.queue.push(rest);
    }
    if (typeof callback === 'function') this.once('finish', callback);
    state.finished = true;
    nextTick(emitFinish, this);
    scheduleFlow(this);
    return this;
  };
  proto.read = function read() {
    const state = streamState(this);
    const queue = state.queue;
    if (queue.length === 0) return null;
    let value;
    if (queue.length === 1) value = queue.pop();
    else if (typeof queue[0] === 'string') value = queue.splice(0).join('');
    else value = Buffer.concat(queue.splice(0));
    maybeEnd(this);
    return value;
  };
  proto.setEncoding = function setEncoding(encoding) {
    streamState(this).decoder = new StringDecoder(encoding);
    return this;
  };
  proto.pause = function pause() {
    streamState(this).flowing = false;
    return this;
  };
  proto.resume = function resume() {
    streamState(this).flowing = true;
    scheduleFlow(this);
    return this;
  };
  proto.isPaused = function isPaused() {
    return streamState(this).flowing === false;
  };
  proto.pipe = function pipe(destination, options) {
    const source = this;
    source.on('data', (chunk) => {
      if (destination.write(chunk) === false && typeof destination.once === 'function') {
        source.pause();
        destination.once('drain', () => source.resume());
      }
    });
    if (options === undefined || options === null || options.end !== false) {
      source.once('end', () => destination.end());
    }
    if (typeof destination.emit === 'function') destination.emit('pipe', source);
    return destination;
  };
  proto.unpipe = function unpipe() {
    return this;
  };
  proto.destroy = function destroy(error) {
    const state = streamState(this);
    if (state.destroyed) return this;
    state.destroyed = true;
    state.queue = [];
    if (typeof this._streamRelease === 'function') this._streamRelease();
    if (error) nextTick(emitError, this, error);
    nextTick(() => this.emit('close'));
    return this;
  };
  ObjectDefineProperty(proto, 'writable', {
    configurable: true, enumerable: false,
    get() { const state = this[kStream]; return state === undefined || !state.ended; },
  });
  ObjectDefineProperty(proto, 'readable', {
    configurable: true, enumerable: false,
    get() { const state = this[kStream]; return state === undefined || !state.endEmitted; },
  });
  ObjectDefineProperty(proto, 'destroyed', {
    configurable: true, enumerable: false,
    get() { const state = this[kStream]; return state !== undefined && state.destroyed; },
  });
}

// Prototype chains reach EventEmitter without running its constructor: its
// listener table is created on first use, so a plain update/digest costs
// nothing for the stream interface.
function inheritEmitter(Ctor) {
  Object.setPrototypeOf(Ctor.prototype, EventEmitter.prototype);
  Object.setPrototypeOf(Ctor, EventEmitter);
  installStream(Ctor.prototype);
}

// ---------------------------------------------------------------------------
// Hash and Hmac.

const kHandle = Symbol('kHandle');
const kFinalized = Symbol('kFinalized');
const kCopyToken = Symbol('kCopyToken');

function hashFinalized() {
  return makeNodeError(Error, 'ERR_CRYPTO_HASH_FINALIZED', 'Digest already called');
}

function checkOutputLength(algorithm, options) {
  if (options === undefined || options === null) return;
  validateObject(options, 'options');
  const length = options.outputLength;
  if (length === undefined) return;
  validateUint32(length, 'options.outputLength');
  const info = digestInfo(algorithm);
  if (info !== null && info[2] !== length) {
    const error = new Error('error:1C8000A8:Provider routines::invalid digest length');
    error.code = 'ERR_OSSL_EVP_NOT_XOF_OR_INVALID_LENGTH';
    throw error;
  }
}

function Hash(algorithm, options) {
  if (!(this instanceof Hash)) return new Hash(algorithm, options);
  let handle;
  if (algorithm === kCopyToken) {
    handle = options;
  } else {
    validateString(algorithm, 'algorithm');
    checkOutputLength(algorithm, options);
    handle = call(OP_HASH_CREATE, null, nameMeta(algorithm), null, null);
  }
  this[kHandle] = handle;
  this[kFinalized] = false;
}
inheritEmitter(Hash);

Hash.prototype.update = function update(data, encoding) {
  if (this[kFinalized]) throw hashFinalized();
  const bytes = viewData(data, 'data', encoding);
  call(OP_HASH_UPDATE, this[kHandle], null, orNull(bytes), null);
  return this;
};

Hash.prototype.digest = function digest(outputEncoding) {
  if (this[kFinalized]) throw hashFinalized();
  this[kFinalized] = true;
  const handle = this[kHandle];
  this[kHandle] = null;
  return encodeOutput(wrap(call(OP_HASH_DIGEST, handle, null, null, null)), outputEncoding);
};

Hash.prototype.copy = function copy(options) {
  if (this[kFinalized]) throw hashFinalized();
  if (options !== undefined && options !== null) validateObject(options, 'options');
  return new Hash(kCopyToken, call(OP_HASH_COPY, this[kHandle], null, null, null));
};

Hash.prototype._streamTransform = function _streamTransform(chunk, encoding) {
  this.update(chunk, encoding);
  return null;
};
Hash.prototype._streamFlush = function _streamFlush() {
  return this.digest();
};
Hash.prototype._streamRelease = function _streamRelease() {
  if (this[kHandle]) call(OP_RELEASE, this[kHandle], null, null, null);
  this[kHandle] = null;
  this[kFinalized] = true;
};

// A secret key's bytes or handle, as createHmac/createCipheriv/hkdf take it.
// Returns [handle, bytes]: exactly one is non-null.
function prepareSecretKey(key, encoding, bufferOnly) {
  if (!bufferOnly && isKeyObject(key)) {
    if (key.type !== 'secret') throw invalidKeyObjectType(key.type, 'secret');
    return [key[kHandle], null];
  }
  if (typeof key === 'string') return [null, Buffer.from(key, encoding === undefined || encoding === 'buffer' ? 'utf8' : encoding)];
  if (isView(key)) return [null, hostView(key)];
  if (isAnyArrayBuffer(key)) return [null, hostView(new U8(key))];
  const expected = ['ArrayBuffer', 'Buffer', 'TypedArray', 'DataView', 'string'];
  if (!bufferOnly) expected.push('KeyObject', 'CryptoKey');
  throw ERR_INVALID_ARG_TYPE('key', expected, key);
}

function Hmac(hmac, key, options) {
  if (!(this instanceof Hmac)) return new Hmac(hmac, key, options);
  validateString(hmac, 'hmac');
  let encoding;
  if (options !== undefined && options !== null) {
    validateObject(options, 'options');
    encoding = options.encoding;
  }
  const [handle, bytes] = prepareSecretKey(key, encoding, false);
  this[kHandle] = call(OP_HMAC_CREATE, handle, nameMeta(hmac), bytes === null ? null : orNull(bytes), null);
  this[kFinalized] = false;
}
inheritEmitter(Hmac);

Hmac.prototype.update = function update(data, encoding) {
  if (this[kFinalized]) throw hashFinalized();
  const bytes = viewData(data, 'data', encoding);
  call(OP_HMAC_UPDATE, this[kHandle], null, orNull(bytes), null);
  return this;
};

Hmac.prototype.digest = function digest(outputEncoding) {
  // Node.js returns an empty result from a repeated digest.
  if (this[kFinalized]) return encodeOutput(Buffer.alloc(0), outputEncoding);
  this[kFinalized] = true;
  const handle = this[kHandle];
  this[kHandle] = null;
  return encodeOutput(wrap(call(OP_HMAC_DIGEST, handle, null, null, null)), outputEncoding);
};

Hmac.prototype._streamTransform = Hash.prototype._streamTransform;
Hmac.prototype._streamFlush = Hash.prototype._streamFlush;
Hmac.prototype._streamRelease = Hash.prototype._streamRelease;

function createHash(algorithm, options) {
  return new Hash(algorithm, options);
}

function createHmac(hmac, key, options) {
  return new Hmac(hmac, key, options);
}

function hash(algorithm, data, outputEncoding) {
  validateString(algorithm, 'algorithm');
  if (typeof data !== 'string' && !isView(data)) throw ERR_INVALID_ARG_TYPE('data', kViewLike, data);
  if (outputEncoding === undefined) outputEncoding = 'hex';
  else validateString(outputEncoding, 'outputEncoding');
  const bytes = typeof data === 'string' ? utf8(data) : hostView(data);
  const digest = wrap(call(OP_HASH_ONESHOT, null, nameMeta(algorithm), orNull(bytes), null));
  return encodeOutput(digest, outputEncoding);
}

let hashesCache = null;
let ciphersCache = null;

function hostList(kind, fallback) {
  if (hostCall === null) return fallback;
  return fromJson(call(OP_LIST, null, utf8(kind), null, null));
}

function getHashes() {
  if (hashesCache === null) {
    hashesCache = hostList('hashes', ['md5', 'sha1', 'sha224', 'sha256', 'sha384', 'sha512']);
  }
  return hashesCache.slice();
}

function getCiphers() {
  if (ciphersCache === null) ciphersCache = hostList('ciphers', []);
  return ciphersCache.slice();
}

const kCurves = ['prime256v1', 'secp256r1', 'secp384r1', 'secp521r1'];
function getCurves() {
  return kCurves.slice();
}

// ---------------------------------------------------------------------------
// Random values.

// Fill `target` (a Uint8Array) from the host CSPRNG, in host-sized pieces.
function fillRandom(target) {
  const length = target.byteLength;
  for (let at = 0; at < length;) {
    const count = Math.min(length - at, kHostMaxOutput);
    const bytes = call(OP_RANDOM_BYTES, null, utf8(String(count)), null, null);
    target.set(bytes, at);
    at += count;
  }
  return target;
}

function randomBuffer(size) {
  if (size <= kHostMaxOutput) return wrap(call(OP_RANDOM_BYTES, null, utf8(String(size)), null, null));
  return fillRandom(Buffer.allocUnsafe(size));
}

// randomUUID and randomInt draw fresh bytes on every call. Node keeps an
// entropy pool for them, but bytes buffered on the JS heap would survive a VM
// snapshot: every request after a reset, and every VM restored from the same
// snapshot, would hand out the same next values. Instead randomUUID is Web
// Crypto's, and randomInt refills a small scratch array in place through Web
// Crypto (in the unikernel, its in-VM CSPRNG, which discards its own buffered
// output whenever a snapshot is restored); the scratch only ever holds bytes
// already handed out.
const kMeta16 = utf8('16');
const kMeta6 = utf8('6');
const kScratch6 = new Uint8Array(6);

function freshBytes(scratch, meta) {
  const web = webcrypto;
  if (web !== undefined && web !== null) return web.getRandomValues(scratch);
  return call(OP_RANDOM_BYTES, null, meta, null, null);
}

function randomBytes(size, callback) {
  validateNumber(size, 'size', 0, kMaxLength);
  if (callback !== undefined) validateFunction(callback, 'callback');
  size = Math.floor(size);
  if (callback === undefined) return randomBuffer(size);
  let buffer;
  try {
    buffer = randomBuffer(size);
  } catch (error) {
    defer(callback, error);
    return;
  }
  defer(callback, null, buffer);
}

function randomTarget(buffer) {
  if (isView(buffer)) return buffer;
  if (isAnyArrayBuffer(buffer)) return buffer;
  throw ERR_INVALID_ARG_TYPE('buf', ['ArrayBuffer', 'ArrayBufferView'], buffer);
}

function assertOffset(offset, elementSize, length) {
  validateNumber(offset, 'offset');
  offset *= elementSize;
  const max = Math.min(length, kMaxLength);
  if (Number.isNaN(offset) || offset > max || offset < 0) {
    throw ERR_OUT_OF_RANGE('offset', '>= 0 && <= ' + max, offset);
  }
  return offset >>> 0;
}

function assertSize(size, elementSize, offset, length) {
  validateNumber(size, 'size');
  size *= elementSize;
  if (Number.isNaN(size) || size > kMaxLength || size < 0) {
    throw ERR_OUT_OF_RANGE('size', '>= 0 && <= ' + kMaxLength, size);
  }
  if (size + offset > length) throw ERR_OUT_OF_RANGE('size + offset', '<= ' + length, size + offset);
  return size >>> 0;
}

function fillTarget(buffer, offset, size) {
  if (size === 0) return;
  const bytes = isView(buffer)
    ? new U8(buffer.buffer, buffer.byteOffset + offset, size)
    : new U8(buffer, offset, size);
  fillRandom(bytes);
}

function randomFillSync(buffer, offset = 0, size) {
  randomTarget(buffer);
  const elementSize = buffer.BYTES_PER_ELEMENT || 1;
  offset = assertOffset(offset, elementSize, buffer.byteLength);
  if (size === undefined) size = buffer.byteLength - offset;
  else size = assertSize(size, elementSize, offset, buffer.byteLength);
  fillTarget(buffer, offset, size);
  return buffer;
}

function randomFill(buffer, offset, size, callback) {
  randomTarget(buffer);
  if (typeof offset === 'function') {
    callback = offset;
    offset = 0;
    size = buffer.byteLength;
  } else if (typeof size === 'function') {
    callback = size;
    offset = assertOffset(offset, buffer.BYTES_PER_ELEMENT || 1, buffer.byteLength);
    size = buffer.byteLength - offset;
  } else {
    validateFunction(callback, 'callback');
    const elementSize = buffer.BYTES_PER_ELEMENT || 1;
    offset = assertOffset(offset, elementSize, buffer.byteLength);
    if (size === undefined) size = buffer.byteLength - offset;
    else size = assertSize(size, elementSize, offset, buffer.byteLength);
  }
  try {
    fillTarget(buffer, offset, size);
  } catch (error) {
    defer(callback, error);
    return;
  }
  defer(callback, null, buffer);
}

const kHex = [];
for (let i = 0; i < 256; i++) kHex.push((i < 16 ? '0' : '') + i.toString(16));

function formatUUID(b, o) {
  return kHex[b[o]] + kHex[b[o + 1]] + kHex[b[o + 2]] + kHex[b[o + 3]] + '-' +
    kHex[b[o + 4]] + kHex[b[o + 5]] + '-' +
    kHex[(b[o + 6] & 0x0f) | 0x40] + kHex[b[o + 7]] + '-' +
    kHex[(b[o + 8] & 0x3f) | 0x80] + kHex[b[o + 9]] + '-' +
    kHex[b[o + 10]] + kHex[b[o + 11]] + kHex[b[o + 12]] + kHex[b[o + 13]] + kHex[b[o + 14]] + kHex[b[o + 15]];
}

function randomUUID(options) {
  if (options !== undefined) {
    validateObject(options, 'options');
    // Never cached here (see above): the option is only validated.
    if (options.disableEntropyCache !== undefined) {
      validateBoolean(options.disableEntropyCache, 'options.disableEntropyCache');
    }
  }
  // The Web Crypto primitive draws fresh bytes on every call.
  if (nativeUUID !== null) return nativeUUID();
  const web = webcrypto;
  // The same RFC 9562 version 4 string, formatted natively.
  if (web !== undefined && web !== null) return web.randomUUID();
  return formatUUID(call(OP_RANDOM_BYTES, null, kMeta16, null, null), 0);
}

// 2^48 - 1: randomInt draws 48-bit values.
const RAND_MAX = 0xFFFF_FFFF_FFFF;

function randomInt(min, max, callback) {
  const minNotSpecified = typeof max === 'undefined' || typeof max === 'function';
  if (minNotSpecified) {
    callback = max;
    max = min;
    min = 0;
  }
  const isSync = typeof callback === 'undefined';
  if (!isSync) validateFunction(callback, 'callback');
  if (!NumberIsSafeInteger(min)) throw ERR_INVALID_ARG_TYPE('min', 'a safe integer', min);
  if (!NumberIsSafeInteger(max)) throw ERR_INVALID_ARG_TYPE('max', 'a safe integer', max);
  if (max <= min) {
    throw ERR_OUT_OF_RANGE('max', 'greater than the value of "min" (' + min + ')', max);
  }
  const range = max - min;
  if (!(range <= RAND_MAX)) {
    throw ERR_OUT_OF_RANGE('max' + (minNotSpecified ? '' : ' - min'), '<= ' + RAND_MAX, range);
  }
  // Rejection sampling: values at or above randLimit would bias the modulo.
  const randLimit = RAND_MAX - (RAND_MAX % range);
  let n;
  for (;;) {
    const b = freshBytes(kScratch6, kMeta6);
    const x = (b[0] * 0x10000 + b[1] * 0x100 + b[2]) * 0x1000000 +
      (b[3] * 0x10000 + b[4] * 0x100 + b[5]);
    if (x < randLimit) {
      n = (x % range) + min;
      break;
    }
  }
  if (isSync) return n;
  nextTick(callback, undefined, n);
}

function getRandomValues(typedArray) {
  const web = globalThis.crypto;
  if (web !== undefined && web !== null && typeof web.getRandomValues === 'function') {
    return web.getRandomValues(typedArray);
  }
  if (!isView(typedArray) || typedArray instanceof Float32Array || typedArray instanceof Float64Array ||
      typedArray instanceof DataView) {
    throw makeNodeError(TypeError, 'ERR_INVALID_ARG_TYPE',
      'The data argument must be an integer-type TypedArray');
  }
  if (typedArray.byteLength > 65536) {
    const error = new Error("The ArrayBufferView's byte length (" + typedArray.byteLength +
      ') exceeds the number of bytes of entropy available via this API (65536)');
    error.name = 'QuotaExceededError';
    throw error;
  }
  return randomFillSync(typedArray);
}

// ---------------------------------------------------------------------------
// Constant-time comparison.

function timingSafeEqual(buf1, buf2) {
  const kTypes = ['ArrayBuffer', 'Buffer', 'TypedArray', 'DataView'];
  if (!isView(buf1) && !isAnyArrayBuffer(buf1)) throw ERR_INVALID_ARG_TYPE('buf1', kTypes, buf1);
  if (!isView(buf2) && !isAnyArrayBuffer(buf2)) throw ERR_INVALID_ARG_TYPE('buf2', kTypes, buf2);
  if (buf1.byteLength !== buf2.byteLength) {
    throw makeNodeError(RangeError, 'ERR_CRYPTO_TIMING_SAFE_EQUAL_LENGTH',
      'Input buffers must have the same byte length');
  }
  const a = isView(buf1) ? hostView(buf1) : hostView(new U8(buf1));
  const b = isView(buf2) ? hostView(buf2) : hostView(new U8(buf2));
  return call(OP_TIMING_SAFE_EQUAL, null, null, orNull(a), orNull(b)) === 1;
}

// ---------------------------------------------------------------------------
// Key derivation.

function asArrayBuffer(bytes) {
  if (bytes.byteOffset === 0 && bytes.byteLength === bytes.buffer.byteLength) return bytes.buffer;
  return bytes.slice().buffer;
}

function pbkdf2Job(password, salt, iterations, keylen, digest) {
  password = binary(password, 'password');
  salt = binary(salt, 'salt');
  validateInt32(iterations, 'iterations', 1);
  validateInt32(keylen, 'keylen', 0);
  validateString(digest, 'digest');
  return [jsonMeta([iterations, keylen, digest]), orNull(password), orNull(salt)];
}

function pbkdf2Sync(password, salt, iterations, keylen, digest) {
  const job = pbkdf2Job(password, salt, iterations, keylen, digest);
  return wrap(call(OP_PBKDF2, null, job[0], job[1], job[2]));
}

function runJob(op, job, callback, convert) {
  let result;
  try {
    result = convert(call(op, null, job[0], job[1], job[2]));
  } catch (error) {
    defer(callback, error);
    return;
  }
  defer(callback, null, result);
}

function pbkdf2(password, salt, iterations, keylen, digest, callback) {
  if (typeof digest === 'function') {
    callback = digest;
    digest = undefined;
  }
  const job = pbkdf2Job(password, salt, iterations, keylen, digest);
  validateFunction(callback, 'callback');
  runJob(OP_PBKDF2, job, callback, wrap);
}

const kScryptDefaults = { N: 16384, r: 8, p: 1, maxmem: 32 << 20 };

function scryptOption(options, long, short, name, fallback) {
  const a = options[long];
  const b = options[short];
  if (a !== undefined && b !== undefined) {
    throw makeNodeError(TypeError, 'ERR_INCOMPATIBLE_OPTION_PAIR',
      'Option "' + long + '" cannot be used in combination with option "' + short + '"');
  }
  const value = a !== undefined ? a : b;
  if (value === undefined) return fallback;
  validateUint32(value, name);
  return value;
}

function scryptJob(password, salt, keylen, options) {
  password = binary(password, 'password');
  salt = binary(salt, 'salt');
  validateInt32(keylen, 'keylen', 0);
  let { N, r, p, maxmem } = kScryptDefaults;
  if (options !== undefined && options !== null) {
    validateObject(options, 'options');
    N = scryptOption(options, 'N', 'cost', 'N', N);
    r = scryptOption(options, 'r', 'blockSize', 'r', r);
    p = scryptOption(options, 'p', 'parallelization', 'p', p);
    if (options.maxmem !== undefined) {
      maxmem = options.maxmem;
      validateInteger(maxmem, 'maxmem', 0);
    }
    if (N === 0) N = kScryptDefaults.N;
    if (r === 0) r = kScryptDefaults.r;
    if (p === 0) p = kScryptDefaults.p;
    if (maxmem === 0) maxmem = kScryptDefaults.maxmem;
  }
  return [jsonMeta([keylen, N, r, p, maxmem]), orNull(password), orNull(salt)];
}

function scryptSync(password, salt, keylen, options) {
  const job = scryptJob(password, salt, keylen, options);
  return wrap(call(OP_SCRYPT, null, job[0], job[1], job[2]));
}

function scrypt(password, salt, keylen, options, callback) {
  if (typeof options === 'function') {
    callback = options;
    options = undefined;
  }
  const job = scryptJob(password, salt, keylen, options);
  validateFunction(callback, 'callback');
  let result;
  try {
    result = wrap(call(OP_SCRYPT, null, job[0], job[1], job[2]));
  } catch (error) {
    // Node.js validates N, r, p and maxmem before it schedules the job.
    if (error.code === 'ERR_CRYPTO_INVALID_SCRYPT_PARAMS') throw error;
    defer(callback, error);
    return;
  }
  defer(callback, null, result);
}

function byteSource(value, name) {
  if (typeof value === 'string') return utf8(value);
  if (isView(value)) return hostView(value);
  if (isAnyArrayBuffer(value)) return hostView(new U8(value));
  throw ERR_INVALID_ARG_TYPE(name, kBinaryLike, value);
}

function hkdfJob(digest, ikm, salt, info, keylen) {
  validateString(digest, 'digest');
  let key;
  if (isKeyObject(ikm)) {
    if (ikm.type !== 'secret') throw invalidKeyObjectType(ikm.type, 'secret');
    key = wrap(call(OP_KEY_EXPORT, ikm[kHandle], jsonMeta(['buffer', null]), null, null));
  } else {
    key = prepareSecretKey(ikm, undefined, true)[1];
  }
  salt = byteSource(salt, 'salt');
  info = byteSource(info, 'info');
  validateInteger(keylen, 'length', 0, kMaxLength);
  if (info.byteLength > 1024) {
    throw ERR_OUT_OF_RANGE('info', 'must not contain more than 1024 bytes', info.byteLength);
  }
  // b = salt || info; meta carries the split.
  let rest;
  if (info.byteLength === 0) rest = salt;
  else if (salt.byteLength === 0) rest = info;
  else rest = Buffer.concat([salt, info]);
  return [jsonMeta([digest, keylen, salt.byteLength]), orNull(key), orNull(rest)];
}

function hkdfSync(digest, ikm, salt, info, keylen) {
  const job = hkdfJob(digest, ikm, salt, info, keylen);
  return asArrayBuffer(call(OP_HKDF, null, job[0], job[1], job[2]));
}

function hkdf(digest, ikm, salt, info, keylen, callback) {
  const job = hkdfJob(digest, ikm, salt, info, keylen);
  validateFunction(callback, 'callback');
  runJob(OP_HKDF, job, callback, asArrayBuffer);
}

// ---------------------------------------------------------------------------
// Ciphers.

const kAuthTag = Symbol('kAuthTag');
const kDecoder = Symbol('kDecoder');
const kDecoderEncoding = Symbol('kDecoderEncoding');
const kAead = Symbol('kAead');

function isAeadName(name) {
  const lower = name.toLowerCase();
  return lower.endsWith('-gcm') || lower === 'chacha20-poly1305';
}

// Output text decoder; one per requested encoding, so multi-byte characters
// split across update() calls decode whole.
function cipherDecoder(self, encoding) {
  let decoder = self[kDecoder];
  if (decoder === null || self[kDecoderEncoding] !== encoding) {
    decoder = new StringDecoder(encoding);
    self[kDecoder] = decoder;
    self[kDecoderEncoding] = encoding;
  }
  return decoder;
}

function initCipher(self, cipher, key, iv, options, encrypt) {
  validateString(cipher, 'cipher');
  let encoding;
  let authTagLength = null;
  if (options !== undefined && options !== null) {
    validateObject(options, 'options');
    if (options.encoding !== undefined) encoding = options.encoding;
    if (options.authTagLength !== undefined) {
      validateUint32(options.authTagLength, 'options.authTagLength');
      authTagLength = options.authTagLength;
    }
  }
  const [handle, bytes] = prepareSecretKey(key, encoding, false);
  const ivBytes = iv === null || iv === undefined ? kEmpty : binary(iv, 'iv');
  self[kHandle] = call(OP_CIPHER_CREATE, handle, jsonMeta([cipher, encrypt, authTagLength]),
    bytes === null ? null : orNull(bytes), orNull(ivBytes));
  self[kAead] = encrypt && isAeadName(cipher);
  self[kAuthTag] = null;
  self[kDecoder] = null;
  self[kDecoderEncoding] = null;
}

function cipherUpdate(data, inputEncoding, outputEncoding) {
  const bytes = viewData(data, 'data', inputEncoding);
  const out = wrap(call(OP_CIPHER_UPDATE, this[kHandle], null, orNull(bytes), null));
  if (outputEncoding && outputEncoding !== 'buffer') {
    return cipherDecoder(this, outputEncoding).write(out);
  }
  return out;
}

function cipherFinal(outputEncoding) {
  const handle = this[kHandle];
  const out = wrap(call(OP_CIPHER_FINAL, handle, null, null, null));
  if (this[kAead]) {
    // The host keeps an AEAD encryption only until its tag is read.
    this[kAuthTag] = wrap(call(OP_CIPHER_GET_AUTH_TAG, handle, null, null, null));
    this[kAead] = false;
  }
  if (outputEncoding && outputEncoding !== 'buffer') {
    return cipherDecoder(this, outputEncoding).end(out);
  }
  return out;
}

function cipherSetAutoPadding(autoPadding) {
  const flag = autoPadding === undefined ? true : !!autoPadding;
  call(OP_CIPHER_SET_AUTO_PADDING, this[kHandle], utf8(flag ? '1' : '0'), null, null);
  return this;
}

function cipherSetAAD(aadbuf, options) {
  if (!isView(aadbuf)) throw ERR_INVALID_ARG_TYPE('buffer', ['Buffer', 'TypedArray', 'DataView'], aadbuf);
  if (options !== undefined && options !== null) {
    validateObject(options, 'options');
    if (options.plaintextLength !== undefined) validateInt32(options.plaintextLength, 'options.plaintextLength', 0);
  }
  call(OP_CIPHER_SET_AAD, this[kHandle], null, orNull(hostView(aadbuf)), null);
  return this;
}

function cipherStreamTransform(chunk, encoding) {
  return this.update(chunk, encoding);
}
function cipherStreamFlush() {
  return this.final();
}
function cipherStreamRelease() {
  if (this[kHandle]) call(OP_RELEASE, this[kHandle], null, null, null);
}

function Cipheriv(cipher, key, iv, options) {
  if (!(this instanceof Cipheriv)) return new Cipheriv(cipher, key, iv, options);
  initCipher(this, cipher, key, iv, options, true);
}
inheritEmitter(Cipheriv);
Cipheriv.prototype.update = cipherUpdate;
Cipheriv.prototype.final = cipherFinal;
Cipheriv.prototype.setAutoPadding = cipherSetAutoPadding;
Cipheriv.prototype.setAAD = cipherSetAAD;
Cipheriv.prototype.getAuthTag = function getAuthTag() {
  const tag = this[kAuthTag];
  if (tag === null) throw invalidState('getAuthTag');
  return Buffer.from(tag);
};
Cipheriv.prototype._streamTransform = cipherStreamTransform;
Cipheriv.prototype._streamFlush = cipherStreamFlush;
Cipheriv.prototype._streamRelease = cipherStreamRelease;

function Decipheriv(cipher, key, iv, options) {
  if (!(this instanceof Decipheriv)) return new Decipheriv(cipher, key, iv, options);
  initCipher(this, cipher, key, iv, options, false);
}
inheritEmitter(Decipheriv);
Decipheriv.prototype.update = cipherUpdate;
Decipheriv.prototype.final = cipherFinal;
Decipheriv.prototype.setAutoPadding = cipherSetAutoPadding;
Decipheriv.prototype.setAAD = cipherSetAAD;
Decipheriv.prototype.setAuthTag = function setAuthTag(tagbuf, encoding) {
  const tag = binary(tagbuf, 'buffer', encoding);
  call(OP_CIPHER_SET_AUTH_TAG, this[kHandle], null, orNull(tag), null);
  return this;
};
Decipheriv.prototype._streamTransform = cipherStreamTransform;
Decipheriv.prototype._streamFlush = cipherStreamFlush;
Decipheriv.prototype._streamRelease = cipherStreamRelease;

function createCipheriv(cipher, key, iv, options) {
  return new Cipheriv(cipher, key, iv, options);
}

function createDecipheriv(cipher, key, iv, options) {
  return new Decipheriv(cipher, key, iv, options);
}

// ---------------------------------------------------------------------------
// KeyObject.

const kKeyType = Symbol('kKeyType');
const kInfo = Symbol('kInfo');
const kSymmetricSize = Symbol('kSymmetricSize');

// Every KeyObject newKey made, shared with util.types.isKeyObject: a brand
// that neither a prototype nor a Proxy can forge.
const keyObjects = core.keyObjects || (core.keyObjects = new WeakSet());

function isKeyObject(value) {
  return keyObjects.has(value);
}

function hidden(object, key, value) {
  ObjectDefineProperty(object, key, { value, writable: true, configurable: true, enumerable: false });
}

// Keys are created only here; the public constructors reject a foreign handle.
function newKey(Class, type, handle, symmetricSize) {
  const key = Object.create(Class.prototype);
  hidden(key, kKeyType, type);
  hidden(key, kHandle, handle);
  hidden(key, kInfo, null);
  hidden(key, kSymmetricSize, symmetricSize);
  keyObjects.add(key);
  return key;
}

function keyInfo(key) {
  let info = key[kInfo];
  if (info === null) {
    info = fromJson(call(OP_KEY_INFO, key[kHandle], null, null, null));
    key[kInfo] = info;
  }
  return info;
}

class KeyObject {
  constructor(type, handle) {
    if (type !== 'secret' && type !== 'public' && type !== 'private') {
      throw ERR_INVALID_ARG_VALUE('type', type);
    }
    throw ERR_INVALID_ARG_TYPE('handle', 'object', handle);
  }

  // The CryptoKey's material is exported once (the host refuses a
  // non-extractable key) and imported into a new KeyObject; the transfer
  // copies are erased.
  static from(key) {
    if (!isCryptoKeyValue(key)) throw ERR_INVALID_ARG_TYPE('key', 'CryptoKey', key);
    if (hostKeyRaw === null || hostKeyDer === null) {
      throw codedError('ERR_CRYPTO_UNAVAILABLE', 'node:crypto requires the web-crypto feature');
    }
    const type = key.type;
    let bytes;
    try {
      bytes = type === 'secret'
        ? hostKeyRaw(key, (key.algorithm.length + 7) >>> 3)
        : hostKeyDer(key, type === 'private' ? 2 : 1);
    } catch (error) {
      if (key.extractable) throw error;
      throw makeNodeError(Error, 'ERR_CRYPTO_UNSUPPORTED_OPERATION',
        'KeyObject.from() of a non-extractable CryptoKey is not supported');
    }
    const view = new FastBuffer(bytes);
    try {
      if (type === 'secret') return createSecretKey(view);
      if (type === 'private') return createPrivateKey({ key: view, format: 'der', type: 'pkcs8' });
      return createPublicKey({ key: view, format: 'der', type: 'spki' });
    } finally {
      view.fill(0);
    }
  }

  get type() {
    return this[kKeyType];
  }

  equals(otherKeyObject) {
    if (!isKeyObject(otherKeyObject)) {
      throw ERR_INVALID_ARG_TYPE('otherKeyObject', 'KeyObject', otherKeyObject);
    }
    if (otherKeyObject === this) return true;
    const type = this.type;
    if (otherKeyObject.type !== type) return false;
    let a, b;
    if (type === 'secret') {
      a = exportRaw(this, 'buffer', null);
      b = exportRaw(otherKeyObject, 'buffer', null);
    } else {
      const encoding = type === 'private' ? 'pkcs8' : 'spki';
      try {
        a = exportRaw(this, 'der', encoding);
        b = exportRaw(otherKeyObject, 'der', encoding);
      } catch (error) {
        return false;
      }
    }
    try {
      return a.byteLength === b.byteLength &&
        call(OP_TIMING_SAFE_EQUAL, null, null, orNull(a), orNull(b)) === 1;
    } finally {
      a.fill(0);
      b.fill(0);
    }
  }
}
ObjectDefineProperty(KeyObject.prototype, Symbol.toStringTag, { value: 'KeyObject', configurable: true });

function exportRaw(key, format, type) {
  return wrap(call(OP_KEY_EXPORT, key[kHandle], jsonMeta([format, type]), null, null));
}

class SecretKeyObject extends KeyObject {
  constructor(handle) {
    super('secret', handle);
  }

  get symmetricKeySize() {
    let size = this[kSymmetricSize];
    if (size === undefined) size = this[kSymmetricSize] = keyInfo(this).symmetricKeySize;
    return size;
  }

  export(options) {
    let format = 'buffer';
    if (options !== undefined) {
      validateObject(options, 'options');
      if (options.format !== undefined) format = options.format;
    }
    if (format === 'buffer') return exportRaw(this, 'buffer', null);
    if (format === 'jwk') return fromJson(exportRaw(this, 'jwk', null));
    throw ERR_INVALID_ARG_VALUE('options.format', format, "must be one of: 'buffer', 'jwk'");
  }
}

class AsymmetricKeyObject extends KeyObject {
  get asymmetricKeyType() {
    return keyInfo(this).asymmetricKeyType;
  }

  get asymmetricKeyDetails() {
    const info = keyInfo(this);
    const details = {};
    if (info.modulusLength !== null) details.modulusLength = info.modulusLength;
    if (info.publicExponent !== null) details.publicExponent = BigInt(info.publicExponent);
    if (info.namedCurve !== null) details.namedCurve = info.namedCurve;
    return details;
  }
}

function exportAsymmetric(key, options, types) {
  validateObject(options, 'options');
  const { format, type } = options;
  if (format === 'jwk') return fromJson(exportRaw(key, 'jwk', null));
  if (format !== 'pem' && format !== 'der') {
    throw ERR_INVALID_ARG_VALUE('options.format', format);
  }
  if (types.indexOf(type) === -1) throw ERR_INVALID_ARG_VALUE('options.type', type);
  if (options.cipher !== undefined || options.passphrase !== undefined) {
    throw makeNodeError(Error, 'ERR_CRYPTO_UNSUPPORTED_OPERATION',
      'Encrypted private key export is not supported');
  }
  const bytes = exportRaw(key, format, type);
  if (format === 'der') return bytes;
  const text = bytes.toString('utf8');
  bytes.fill(0);
  return text;
}

class PublicKeyObject extends AsymmetricKeyObject {
  constructor(handle) {
    super('public', handle);
  }

  export(options) {
    return exportAsymmetric(this, options, ['spki', 'pkcs1']);
  }
}

class PrivateKeyObject extends AsymmetricKeyObject {
  constructor(handle) {
    super('private', handle);
  }

  export(options) {
    return exportAsymmetric(this, options, ['pkcs8', 'pkcs1', 'sec1']);
  }
}

function createSecretKey(key, encoding) {
  const bytes = prepareSecretKey(key, encoding, true)[1];
  const handle = call(OP_KEY_SECRET, null, null, orNull(bytes), null);
  return newKey(SecretKeyObject, 'secret', handle, bytes.byteLength);
}

const kKeyTypes = ['string', 'ArrayBuffer', 'Buffer', 'TypedArray', 'DataView', 'KeyObject', 'CryptoKey'];

// A key argument as { keyObject } or { data, format, type } for the host.
function prepareAsymmetricKey(key, name) {
  if (isKeyObject(key)) return { keyObject: key };
  if (isCryptoKeyValue(key)) return { keyObject: KeyObject.from(key) };
  if (typeof key === 'string' || isView(key) || isAnyArrayBuffer(key)) {
    return { data: binary(key, name), format: 'pem', type: null };
  }
  if (key !== null && typeof key === 'object') {
    const data = key.key;
    if (isKeyObject(data)) return { keyObject: data };
    if (isCryptoKeyValue(data)) return { keyObject: KeyObject.from(data) };
    const format = key.format === undefined ? 'pem' : key.format;
    if (format === 'jwk') {
      validateObject(data, name + '.key');
      return { data: utf8(JSON.stringify(data)), format: 'jwk', type: null };
    }
    if (format !== 'pem' && format !== 'der') throw ERR_INVALID_ARG_VALUE(name + '.format', format);
    if (typeof data !== 'string' && !isView(data) && !isAnyArrayBuffer(data)) {
      throw ERR_INVALID_ARG_TYPE(name + '.key', kKeyTypes, data);
    }
    const type = key.type === undefined ? null : key.type;
    if (format === 'der' && type === null) throw ERR_INVALID_ARG_VALUE(name + '.type', undefined);
    if (type !== null) validateString(type, name + '.type');
    const encoding = typeof data === 'string' && format === 'der' ? key.encoding : undefined;
    return { data: binary(data, name + '.key', encoding), format, type };
  }
  throw ERR_INVALID_ARG_TYPE(name, kKeyTypes, key);
}

function importKey(op, prepared) {
  return call(op, null, jsonMeta([prepared.format, prepared.type]), orNull(prepared.data), null);
}

function createPublicKey(key) {
  const prepared = prepareAsymmetricKey(key, 'key');
  if (prepared.keyObject !== undefined) {
    const source = prepared.keyObject;
    if (source.type !== 'private') throw invalidKeyObjectType(source.type, 'private');
    return newKey(PublicKeyObject, 'public', call(OP_KEY_PUBLIC, source[kHandle], null, null, null));
  }
  return newKey(PublicKeyObject, 'public', importKey(OP_KEY_PUBLIC, prepared));
}

function createPrivateKey(key) {
  const prepared = prepareAsymmetricKey(key, 'key');
  if (prepared.keyObject !== undefined) {
    throw ERR_INVALID_ARG_TYPE('key', ['string', 'ArrayBuffer', 'Buffer', 'TypedArray', 'DataView'], key);
  }
  return newKey(PrivateKeyObject, 'private', importKey(OP_KEY_PRIVATE, prepared));
}

// ---------------------------------------------------------------------------
// Key generation.

function keyPairJob(type, options) {
  validateString(type, 'type');
  if (options !== undefined) validateObject(options, 'options');
  const opts = options === undefined ? {} : options;
  let meta;
  switch (type) {
    case 'rsa':
    case 'rsa-pss': {
      validateObject(options, 'options');
      const { modulusLength } = opts;
      validateUint32(modulusLength, 'options.modulusLength');
      let { publicExponent } = opts;
      if (publicExponent === undefined) publicExponent = 0x10001;
      else validateUint32(publicExponent, 'options.publicExponent');
      meta = [type, modulusLength, null, publicExponent];
      break;
    }
    case 'ec': {
      validateObject(options, 'options');
      validateString(opts.namedCurve, 'options.namedCurve');
      if (opts.paramEncoding !== undefined && opts.paramEncoding !== 'named') {
        throw ERR_INVALID_ARG_VALUE('options.paramEncoding', opts.paramEncoding);
      }
      meta = [type, null, opts.namedCurve, null];
      break;
    }
    case 'ed25519':
    case 'x25519':
      meta = [type, null, null, null];
      break;
    default:
      throw ERR_INVALID_ARG_VALUE('type', type, 'must be a supported key type');
  }
  const { publicKeyEncoding, privateKeyEncoding } = opts;
  if (publicKeyEncoding !== undefined) validateObject(publicKeyEncoding, 'options.publicKeyEncoding');
  if (privateKeyEncoding !== undefined) validateObject(privateKeyEncoding, 'options.privateKeyEncoding');
  return { meta: jsonMeta(meta), publicKeyEncoding, privateKeyEncoding };
}

function encodeGenerated(key, encoding) {
  if (encoding === undefined) return key;
  return key.export(encoding);
}

function runKeyPair(job) {
  const privateHandle = call(OP_KEY_GENERATE_PAIR, null, job.meta, null, null);
  const publicHandle = call(OP_KEY_PUBLIC, privateHandle, null, null, null);
  const privateKey = newKey(PrivateKeyObject, 'private', privateHandle);
  const publicKey = newKey(PublicKeyObject, 'public', publicHandle);
  return {
    publicKey: encodeGenerated(publicKey, job.publicKeyEncoding),
    privateKey: encodeGenerated(privateKey, job.privateKeyEncoding),
  };
}

function generateKeyPairSync(type, options) {
  return runKeyPair(keyPairJob(type, options));
}

function generateKeyPair(type, options, callback) {
  if (typeof options === 'function') {
    callback = options;
    options = undefined;
  }
  validateFunction(callback, 'callback');
  const job = keyPairJob(type, options);
  let pair;
  try {
    pair = runKeyPair(job);
  } catch (error) {
    defer(callback, error);
    return;
  }
  defer(callback, null, pair.publicKey, pair.privateKey);
}
ObjectDefineProperty(generateKeyPair, Symbol.for('nodejs.util.promisify.custom'), {
  value: function generateKeyPairPromisified(type, options) {
    return new Promise((resolve, reject) => {
      generateKeyPair(type, options, (err, publicKey, privateKey) => {
        if (err) reject(err);
        else resolve({ publicKey, privateKey });
      });
    });
  },
  configurable: true,
});

function secretKeyLength(type, options) {
  validateString(type, 'type');
  validateObject(options, 'options');
  const { length } = options;
  switch (type) {
    case 'hmac':
      validateInteger(length, 'options.length', 8, kInt32Max);
      return Math.floor(length / 8);
    case 'aes':
      if (length !== 128 && length !== 192 && length !== 256) {
        throw ERR_INVALID_ARG_VALUE('options.length', length, 'must be one of: 128, 192, 256');
      }
      return length / 8;
    default:
      throw ERR_INVALID_ARG_VALUE('type', type, 'must be a supported key type');
  }
}

function generateSecret(size) {
  const bytes = randomBuffer(size);
  try {
    return newKey(SecretKeyObject, 'secret', call(OP_KEY_SECRET, null, null, orNull(bytes), null), size);
  } finally {
    bytes.fill(0);
  }
}

function generateKeySync(type, options) {
  return generateSecret(secretKeyLength(type, options));
}

function generateKey(type, options, callback) {
  if (typeof options === 'function') {
    callback = options;
    options = undefined;
  }
  validateFunction(callback, 'callback');
  const size = secretKeyLength(type, options);
  let key;
  try {
    key = generateSecret(size);
  } catch (error) {
    defer(callback, error);
    return;
  }
  defer(callback, null, key);
}

// ---------------------------------------------------------------------------
// Diffie-Hellman over KeyObjects (X25519, ECDH).

function diffieHellman(options, callback) {
  validateObject(options, 'options');
  if (callback !== undefined) validateFunction(callback, 'callback');
  const { privateKey, publicKey } = options;
  if (!isKeyObject(privateKey)) throw ERR_INVALID_ARG_VALUE('options.privateKey', privateKey);
  if (!isKeyObject(publicKey)) throw ERR_INVALID_ARG_VALUE('options.publicKey', publicKey);
  if (privateKey.type !== 'private') throw invalidKeyObjectType(privateKey.type, 'private');
  if (publicKey.type !== 'public' && publicKey.type !== 'private') {
    throw invalidKeyObjectType(publicKey.type, 'private or public');
  }
  const privateType = privateKey.asymmetricKeyType;
  const publicType = publicKey.asymmetricKeyType;
  if (privateType !== publicType) {
    throw makeNodeError(Error, 'ERR_CRYPTO_INCOMPATIBLE_KEY',
      'Incompatible key types for Diffie-Hellman: ' + privateType + ' and ' + publicType);
  }
  let secret;
  try {
    const peer = publicKey.type === 'private' ? createPublicKey(publicKey) : publicKey;
    const der = exportRaw(peer, 'der', 'spki');
    secret = wrap(call(OP_DIFFIE_HELLMAN, privateKey[kHandle], null, orNull(der), null));
  } catch (error) {
    if (callback === undefined) throw error;
    defer(callback, error);
    return;
  }
  if (callback === undefined) return secret;
  defer(callback, null, secret);
}

// ---------------------------------------------------------------------------
// Classical ECDH class & createECDH() (P-256, P-384, P-521).

const kEcdhCurves = Object.freeze({
  prime256v1: Object.freeze({
    crv: 'P-256',
    namedCurve: 'prime256v1',
    len: 32,
    oid: [0xa0, 0x0a, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07],
    p: 0xffffffff00000001000000000000000000000000ffffffffffffffffffffffffn,
    b: 0x5ac635d8aa3a93e7b3ebbd55769886bc651d06b0cc53b0f63bce3c3e27d2604bn,
  }),
  secp384r1: Object.freeze({
    crv: 'P-384',
    namedCurve: 'secp384r1',
    len: 48,
    oid: [0xa0, 0x07, 0x06, 0x05, 0x2b, 0x81, 0x04, 0x00, 0x22],
    p: 0xfffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffeffffffff0000000000000000ffffffffn,
    b: 0xb3312fa7e23ee7e4988e056be3f82d19181d9c6efe8141120314088f5013875ac656398d8a2ed19d2a85c8edd3ec2aefn,
  }),
  secp521r1: Object.freeze({
    crv: 'P-521',
    namedCurve: 'secp521r1',
    len: 66,
    oid: [0xa0, 0x07, 0x06, 0x05, 0x2b, 0x81, 0x04, 0x00, 0x23],
    p: 0x01ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffn,
    b: 0x0051953eb9618e1c9a1f929a21a0b68540eea2da725b99b315f3b8b489918ef109e156193951ec7e937b1652c0bd3bb1bf073573df883d2c34f1ef451fd46b503f00n,
  }),
});

function lookupEcdhCurve(curveName) {
  validateString(curveName, 'curve');
  if (curveName === 'prime256v1' || curveName === 'secp256r1' || curveName === 'P-256') return kEcdhCurves.prime256v1;
  if (curveName === 'secp384r1' || curveName === 'P-384') return kEcdhCurves.secp384r1;
  if (curveName === 'secp521r1' || curveName === 'P-521') return kEcdhCurves.secp521r1;
  throw makeNodeError(TypeError, 'ERR_CRYPTO_ECDH_INVALID_CURVE', 'Invalid EC curve name');
}

function ecdhBytesToBigInt(bytes) {
  let v = 0n;
  for (let i = 0; i < bytes.length; i++) v = (v << 8n) | BigInt(bytes[i]);
  return v;
}

function ecdhBigIntToBytes(v, len) {
  const out = new U8(len);
  let cur = v;
  for (let i = len - 1; i >= 0; i--) {
    out[i] = Number(cur & 0xffn);
    cur >>= 8n;
  }
  return out;
}

function ecdhModPow(base, exp, mod) {
  let result = 1n;
  let b = base % mod;
  let e = exp;
  while (e > 0n) {
    if (e & 1n) result = (result * b) % mod;
    b = (b * b) % mod;
    e >>= 1n;
  }
  return result;
}

function ecdhCurveRhs(c, x) {
  const p = c.p;
  let r = (((x * x) % p) * x - 3n * x + c.b) % p;
  if (r < 0n) r += p;
  return r;
}

function ecdhDecodePoint(c, buf) {
  const len = c.len;
  const tag = buf.length > 0 ? buf[0] : -1;
  if (buf.length === 1 + 2 * len && (tag === 4 || tag === 6 || tag === 7)) {
    const x = buf.subarray(1, 1 + len);
    const y = buf.subarray(1 + len, 1 + 2 * len);
    const xi = ecdhBytesToBigInt(x);
    const yi = ecdhBytesToBigInt(y);
    if (xi >= c.p || yi >= c.p) {
      throw makeNodeError(Error, 'ERR_CRYPTO_ECDH_INVALID_PUBLIC_KEY', 'Public key is not valid for specified curve');
    }
    if ((tag === 6 || tag === 7) && (y[len - 1] & 1) !== (tag & 1)) {
      throw makeNodeError(Error, 'ERR_CRYPTO_ECDH_INVALID_PUBLIC_KEY', 'Public key is not valid for specified curve');
    }
    if ((yi * yi) % c.p !== ecdhCurveRhs(c, xi)) {
      throw makeNodeError(Error, 'ERR_CRYPTO_ECDH_INVALID_PUBLIC_KEY', 'Public key is not valid for specified curve');
    }
    return { x: Buffer.from(x), y: Buffer.from(y) };
  }
  if (buf.length === 1 + len && (tag === 2 || tag === 3)) {
    const x = buf.subarray(1, 1 + len);
    const xi = ecdhBytesToBigInt(x);
    if (xi >= c.p) {
      throw makeNodeError(Error, 'ERR_CRYPTO_ECDH_INVALID_PUBLIC_KEY', 'Public key is not valid for specified curve');
    }
    const rhs = ecdhCurveRhs(c, xi);
    let yi = ecdhModPow(rhs, (c.p + 1n) >> 2n, c.p);
    if ((yi * yi) % c.p !== rhs) {
      throw makeNodeError(Error, 'ERR_CRYPTO_ECDH_INVALID_PUBLIC_KEY', 'Public key is not valid for specified curve');
    }
    if ((yi & 1n) !== BigInt(tag & 1)) yi = c.p - yi;
    return { x: Buffer.from(x), y: Buffer.from(ecdhBigIntToBytes(yi, len)) };
  }
  throw makeNodeError(Error, 'ERR_CRYPTO_ECDH_INVALID_PUBLIC_KEY', 'Public key is not valid for specified curve');
}

function ecdhEncodePoint(c, x, y, format) {
  const fmt = format === undefined || format === null ? 'uncompressed' : format;
  if (fmt === 'uncompressed') {
    const out = Buffer.allocUnsafe(1 + 2 * c.len);
    out[0] = 4;
    x.copy(out, 1);
    y.copy(out, 1 + c.len);
    return out;
  }
  if (fmt === 'compressed') {
    const out = Buffer.allocUnsafe(1 + c.len);
    out[0] = (y[c.len - 1] & 1) ? 3 : 2;
    x.copy(out, 1);
    return out;
  }
  if (fmt === 'hybrid') {
    const out = Buffer.allocUnsafe(1 + 2 * c.len);
    out[0] = (y[c.len - 1] & 1) ? 7 : 6;
    x.copy(out, 1);
    y.copy(out, 1 + c.len);
    return out;
  }
  throw makeNodeError(TypeError, 'ERR_CRYPTO_ECDH_INVALID_FORMAT', 'Invalid ECDH format: ' + fmt);
}

function ecdhBuildSec1Der(c, dPadded) {
  const bodyLen = 3 + 2 + c.len + c.oid.length;
  const der = new U8(2 + bodyLen);
  let o = 0;
  der[o++] = 0x30;
  der[o++] = bodyLen;
  der[o++] = 0x02;
  der[o++] = 0x01;
  der[o++] = 0x01;
  der[o++] = 0x04;
  der[o++] = c.len;
  der.set(dPadded, o);
  o += c.len;
  for (let i = 0; i < c.oid.length; i++) der[o++] = c.oid[i];
  return der;
}

class ECDH {
  constructor(curveName) {
    this._curve = lookupEcdhCurve(curveName);
    this._privateKey = null;
    this._x = null;
    this._y = null;
    this._d = null;
  }

  _storeFromPrivateKey(keyObj) {
    const jwk = keyObj.export({ format: 'jwk' });
    this._privateKey = keyObj;
    this._x = Buffer.from(jwk.x, 'base64url');
    this._y = Buffer.from(jwk.y, 'base64url');
    this._d = Buffer.from(jwk.d, 'base64url');
  }

  generateKeys(encoding, format) {
    const { privateKey } = generateKeyPairSync('ec', { namedCurve: this._curve.namedCurve });
    this._storeFromPrivateKey(privateKey);
    return this.getPublicKey(encoding, format);
  }

  setPrivateKey(privateKey, encoding) {
    const raw = binary(privateKey, 'privateKey', encoding);
    const c = this._curve;
    if (raw.length === 0 || raw.length > c.len) {
      throw makeNodeError(Error, 'ERR_CRYPTO_INVALID_KEYLEN', 'Private key is not valid for specified curve');
    }
    const padded = new U8(c.len);
    padded.set(raw, c.len - raw.length);
    const der = ecdhBuildSec1Der(c, padded);
    const keyObj = createPrivateKey({ key: der, format: 'der', type: 'sec1' });
    this._storeFromPrivateKey(keyObj);
    return this;
  }

  setPublicKey(publicKey, encoding) {
    const raw = binary(publicKey, 'publicKey', encoding);
    const { x, y } = ecdhDecodePoint(this._curve, raw);
    this._x = x;
    this._y = y;
    return this;
  }

  getPrivateKey(encoding) {
    if (this._d === null) {
      throw makeNodeError(Error, 'ERR_CRYPTO_ECDH_INVALID_PRIVATE_KEY', 'Failed to get ECDH private key');
    }
    return encodeOutput(Buffer.from(this._d), encoding);
  }

  getPublicKey(encoding, format) {
    if (this._x === null || this._y === null) {
      throw makeNodeError(Error, 'ERR_CRYPTO_ECDH_INVALID_PUBLIC_KEY', 'Failed to get ECDH public key');
    }
    return encodeOutput(ecdhEncodePoint(this._curve, this._x, this._y, format), encoding);
  }

  computeSecret(otherPublicKey, inputEncoding, outputEncoding) {
    if (this._privateKey === null) {
      throw makeNodeError(Error, 'ERR_CRYPTO_ECDH_INVALID_PRIVATE_KEY', 'ECDH key pair not generated');
    }
    const raw = binary(otherPublicKey, 'otherPublicKey', inputEncoding);
    const c = this._curve;
    const { x, y } = ecdhDecodePoint(c, raw);
    const peerKey = createPublicKey({
      key: {
        kty: 'EC',
        crv: c.crv,
        x: x.toString('base64url'),
        y: y.toString('base64url'),
      },
      format: 'jwk',
    });
    const secret = diffieHellman({ privateKey: this._privateKey, publicKey: peerKey });
    return encodeOutput(secret, outputEncoding);
  }

  static convertKey(key, curve, inputEncoding, outputEncoding, format) {
    const c = lookupEcdhCurve(curve);
    const raw = binary(key, 'key', inputEncoding);
    const { x, y } = ecdhDecodePoint(c, raw);
    return encodeOutput(ecdhEncodePoint(c, x, y, format), outputEncoding);
  }
}

function createECDH(curveName) {
  return new ECDH(curveName);
}

// ---------------------------------------------------------------------------
// Sign and Verify.

function signOptions(key) {
  let padding = null, saltLength = null, dsaEncoding = null;
  if (key !== null && typeof key === 'object' && !isKeyObject(key) && !isView(key) && !isAnyArrayBuffer(key)) {
    if (key.padding !== undefined) {
      validateInt32(key.padding, 'key.padding', -kInt32Max - 1);
      padding = key.padding;
    }
    if (key.saltLength !== undefined) {
      validateInt32(key.saltLength, 'key.saltLength', -kInt32Max - 1);
      saltLength = key.saltLength;
    }
    if (key.dsaEncoding !== undefined) {
      if (key.dsaEncoding !== 'der' && key.dsaEncoding !== 'ieee-p1363') {
        throw ERR_INVALID_ARG_VALUE('options.dsaEncoding', key.dsaEncoding);
      }
      dsaEncoding = key.dsaEncoding;
    }
  }
  return [padding, saltLength, dsaEncoding];
}

// [handle, temporary] for a signing key; a temporary handle is released after use.
function signingKey(key) {
  if (!key) throw makeNodeError(TypeError, 'ERR_CRYPTO_SIGN_KEY_REQUIRED', 'No key provided to sign');
  const prepared = prepareAsymmetricKey(key, 'key');
  if (prepared.keyObject !== undefined) {
    const object = prepared.keyObject;
    if (object.type !== 'private') throw invalidKeyObjectType(object.type, 'private');
    return [object[kHandle], false];
  }
  return [importKey(OP_KEY_PRIVATE, prepared), true];
}

function verifyingKey(key) {
  const prepared = prepareAsymmetricKey(key, 'key');
  if (prepared.keyObject !== undefined) {
    const object = prepared.keyObject;
    if (object.type !== 'public' && object.type !== 'private') {
      throw invalidKeyObjectType(object.type, 'private or public');
    }
    return [object[kHandle], false];
  }
  return [importKey(OP_KEY_PUBLIC, prepared), true];
}

function signWith(algorithm, data, key) {
  const options = signOptions(key);
  const [handle, temporary] = signingKey(key);
  try {
    const meta = jsonMeta([algorithm, options[0], options[1], options[2]]);
    return wrap(call(OP_SIGN, handle, meta, orNull(data), null));
  } finally {
    if (temporary) call(OP_RELEASE, handle, null, null, null);
  }
}

function verifyWith(algorithm, data, key, signature) {
  const options = signOptions(key);
  const [handle, temporary] = verifyingKey(key);
  try {
    const meta = jsonMeta([algorithm, options[0], options[1], options[2]]);
    return call(OP_VERIFY, handle, meta, orNull(data), orNull(signature)) === 1;
  } finally {
    if (temporary) call(OP_RELEASE, handle, null, null, null);
  }
}

const kAlgorithm = Symbol('kAlgorithm');
const kChunks = Symbol('kChunks');

function initSigner(self, algorithm, options) {
  validateString(algorithm, 'algorithm');
  if (options !== undefined && options !== null) validateObject(options, 'options');
  const info = digestInfo(algorithm);
  if (info === null) throw makeNodeError(TypeError, 'ERR_CRYPTO_INVALID_DIGEST', 'Invalid digest: ' + algorithm);
  self[kAlgorithm] = info[1];
  self[kChunks] = [];
}

// Buffered message chunks; the host signs whole messages.
function signerUpdate(data, encoding) {
  const chunks = this[kChunks];
  if (chunks === null) throw invalidState('update');
  if (typeof data === 'string') chunks.push(Buffer.from(data, encoding === undefined || encoding === 'buffer' ? 'utf8' : encoding));
  else if (isView(data)) chunks.push(Buffer.from(new U8(data.buffer, data.byteOffset, data.byteLength)));
  else throw ERR_INVALID_ARG_TYPE('data', kViewLike, data);
  return this;
}

function takeMessage(self, op) {
  const chunks = self[kChunks];
  if (chunks === null) throw invalidState(op);
  self[kChunks] = null;
  if (chunks.length === 0) return kEmpty;
  if (chunks.length === 1) return chunks[0];
  return Buffer.concat(chunks);
}

function signerStreamTransform(chunk, encoding) {
  this.update(chunk, encoding);
  return null;
}
function signerStreamFlush() {
  return null;
}

function Sign(algorithm, options) {
  if (!(this instanceof Sign)) return new Sign(algorithm, options);
  initSigner(this, algorithm, options);
}
inheritEmitter(Sign);
Sign.prototype.update = signerUpdate;
Sign.prototype.sign = function sign(privateKey, outputEncoding) {
  const algorithm = this[kAlgorithm];
  const data = takeMessage(this, 'sign');
  return encodeOutput(signWith(algorithm, data, privateKey), outputEncoding);
};
Sign.prototype._streamTransform = signerStreamTransform;
Sign.prototype._streamFlush = signerStreamFlush;

function Verify(algorithm, options) {
  if (!(this instanceof Verify)) return new Verify(algorithm, options);
  initSigner(this, algorithm, options);
}
inheritEmitter(Verify);
Verify.prototype.update = signerUpdate;
Verify.prototype.verify = function verify(object, signature, sigEncoding) {
  const algorithm = this[kAlgorithm];
  const sig = binary(signature, 'signature', sigEncoding);
  const data = takeMessage(this, 'verify');
  return verifyWith(algorithm, data, object, sig);
};
Verify.prototype._streamTransform = signerStreamTransform;
Verify.prototype._streamFlush = signerStreamFlush;

function createSign(algorithm, options) {
  return new Sign(algorithm, options);
}

function createVerify(algorithm, options) {
  return new Verify(algorithm, options);
}

function oneShotAlgorithm(algorithm) {
  if (algorithm === null || algorithm === undefined) return null;
  validateString(algorithm, 'algorithm');
  return algorithm;
}

function sign(algorithm, data, key, callback) {
  algorithm = oneShotAlgorithm(algorithm);
  if (callback !== undefined) validateFunction(callback, 'callback');
  data = binary(data, 'data');
  if (!key) throw makeNodeError(TypeError, 'ERR_CRYPTO_SIGN_KEY_REQUIRED', 'No key provided to sign');
  if (callback === undefined) return signWith(algorithm, data, key);
  let signature;
  try {
    signature = signWith(algorithm, data, key);
  } catch (error) {
    defer(callback, error);
    return;
  }
  defer(callback, null, signature);
}

function verify(algorithm, data, key, signature, callback) {
  algorithm = oneShotAlgorithm(algorithm);
  if (callback !== undefined) validateFunction(callback, 'callback');
  data = binary(data, 'data');
  if (!isView(signature) && !isAnyArrayBuffer(signature)) {
    throw ERR_INVALID_ARG_TYPE('signature', ['ArrayBuffer', 'Buffer', 'TypedArray', 'DataView'], signature);
  }
  signature = binary(signature, 'signature');
  if (callback === undefined) return verifyWith(algorithm, data, key, signature);
  let result;
  try {
    result = verifyWith(algorithm, data, key, signature);
  } catch (error) {
    defer(callback, error);
    return;
  }
  defer(callback, null, result);
}

// ---------------------------------------------------------------------------
// Asymmetric encryption & decryption (RSA-OAEP, RSA PKCS#1 v1.5, RSA raw).

function asymCryptOptions(key, allowOaep) {
  let padding = null, oaepHash = null, oaepLabel = null;
  if (key !== null && typeof key === 'object' && !isKeyObject(key) && !isCryptoKeyValue(key) &&
      !isView(key) && !isAnyArrayBuffer(key)) {
    if (key.padding !== undefined) {
      validateInt32(key.padding, 'key.padding', 0);
      padding = key.padding;
    }
    if (allowOaep && key.oaepHash !== undefined) {
      validateString(key.oaepHash, 'key.oaepHash');
      oaepHash = key.oaepHash;
    }
    if (allowOaep && key.oaepLabel !== undefined && key.oaepLabel !== null) {
      if (!isView(key.oaepLabel) && !isAnyArrayBuffer(key.oaepLabel)) {
        throw ERR_INVALID_ARG_TYPE('key.oaepLabel', ['ArrayBuffer', 'Buffer', 'TypedArray', 'DataView'], key.oaepLabel);
      }
      oaepLabel = binary(key.oaepLabel, 'key.oaepLabel');
    }
  }
  return [padding, oaepHash, oaepLabel];
}

function publicEncrypt(key, buffer) {
  const data = binary(buffer, 'buffer');
  const [padding, oaepHash, oaepLabel] = asymCryptOptions(key, true);
  const [handle, temporary] = verifyingKey(key);
  try {
    const meta = jsonMeta([padding, oaepHash]);
    return wrap(call(OP_PUBLIC_ENCRYPT, handle, meta, orNull(data), oaepLabel ? orNull(oaepLabel) : null));
  } finally {
    if (temporary) call(OP_RELEASE, handle, null, null, null);
  }
}

function privateDecrypt(key, buffer) {
  const data = binary(buffer, 'buffer');
  const [padding, oaepHash, oaepLabel] = asymCryptOptions(key, true);
  const [handle, temporary] = signingKey(key);
  try {
    const meta = jsonMeta([padding, oaepHash]);
    return wrap(call(OP_PRIVATE_DECRYPT, handle, meta, orNull(data), oaepLabel ? orNull(oaepLabel) : null));
  } finally {
    if (temporary) call(OP_RELEASE, handle, null, null, null);
  }
}

function privateEncrypt(key, buffer) {
  const data = binary(buffer, 'buffer');
  const [padding] = asymCryptOptions(key, false);
  const [handle, temporary] = signingKey(key);
  try {
    const meta = jsonMeta([padding]);
    return wrap(call(OP_PRIVATE_ENCRYPT, handle, meta, orNull(data), null));
  } finally {
    if (temporary) call(OP_RELEASE, handle, null, null, null);
  }
}

function publicDecrypt(key, buffer) {
  const data = binary(buffer, 'buffer');
  const [padding] = asymCryptOptions(key, false);
  const [handle, temporary] = verifyingKey(key);
  try {
    const meta = jsonMeta([padding]);
    return wrap(call(OP_PUBLIC_DECRYPT, handle, meta, orNull(data), null));
  } finally {
    if (temporary) call(OP_RELEASE, handle, null, null, null);
  }
}

function getCipherInfo(nameOrNid, options) {
  if (typeof nameOrNid !== 'string' && typeof nameOrNid !== 'number') {
    throw ERR_INVALID_ARG_TYPE('nameOrNid', ['string', 'number'], nameOrNid);
  }
  if (options !== undefined) validateObject(options, 'options');
  if (typeof nameOrNid !== 'string') return undefined;
  const raw = call(OP_CIPHER_INFO, null, utf8(nameOrNid), null, null);
  if (raw == null) return undefined;
  const info = fromJson(raw);
  if (options !== undefined) {
    if (options.keyLength !== undefined) {
      validateInt32(options.keyLength, 'options.keyLength', 1);
      if (info.keyLength !== options.keyLength) return undefined;
    }
    if (options.ivLength !== undefined) {
      validateInt32(options.ivLength, 'options.ivLength', 0);
      if (info.mode === 'gcm') {
        if (options.ivLength < 1) return undefined;
      } else if (info.ivLength !== options.ivLength) {
        return undefined;
      }
    }
  }
  return info;
}

function randomUUIDv7() {
  const b = call(OP_RANDOM_BYTES, null, kMeta16, null, null);
  const ts = Date.now();
  const hi = Math.floor(ts / 0x10000);
  const lo = ts % 0x10000;
  b[0] = (hi >>> 24) & 0xff;
  b[1] = (hi >>> 16) & 0xff;
  b[2] = (hi >>> 8) & 0xff;
  b[3] = hi & 0xff;
  b[4] = (lo >>> 8) & 0xff;
  b[5] = lo & 0xff;
  b[6] = (b[6] & 0x0f) | 0x70;
  b[8] = (b[8] & 0x3f) | 0x80;
  return kHex[b[0]] + kHex[b[1]] + kHex[b[2]] + kHex[b[3]] + '-' +
    kHex[b[4]] + kHex[b[5]] + '-' +
    kHex[b[6]] + kHex[b[7]] + '-' +
    kHex[b[8]] + kHex[b[9]] + '-' +
    kHex[b[10]] + kHex[b[11]] + kHex[b[12]] + kHex[b[13]] + kHex[b[14]] + kHex[b[15]];
}

// ---------------------------------------------------------------------------
// WebCrypto and constants.

const webcrypto = globalThis.crypto;
const subtle = webcrypto !== undefined && webcrypto !== null ? webcrypto.subtle : undefined;

const constants = Object.freeze({
  __proto__: null,
  OPENSSL_VERSION_NUMBER: 0x30000100,
  RSA_PKCS1_PADDING: 1,
  RSA_NO_PADDING: 3,
  RSA_PKCS1_OAEP_PADDING: 4,
  RSA_X931_PADDING: 5,
  RSA_PKCS1_PSS_PADDING: 6,
  RSA_PSS_SALTLEN_DIGEST: -1,
  RSA_PSS_SALTLEN_MAX_SIGN: -2,
  RSA_PSS_SALTLEN_AUTO: -2,
  TLS1_VERSION: 769,
  TLS1_1_VERSION: 770,
  TLS1_2_VERSION: 771,
  TLS1_3_VERSION: 772,
  POINT_CONVERSION_COMPRESSED: 2,
  POINT_CONVERSION_UNCOMPRESSED: 4,
  POINT_CONVERSION_HYBRID: 6,
});

function getFips() {
  return 0;
}

function setFips(val) {
  validateBoolean(Boolean(val), 'bool');
  if (val) {
    throw makeNodeError(Error, 'ERR_CRYPTO_FIPS_UNAVAILABLE', 'Cannot set FIPS mode in a non-FIPS build.');
  }
}

function cryptoNotImpl(name) {
  return makeNodeError(Error, 'ERR_NOT_IMPLEMENTED', `crypto.${name} is not implemented in this runtime`);
}

function secureHeapUsed() {
  return { total: 0, min: 0, used: 0, utilization: 0 };
}

function setEngine(engine) {
  throw makeNodeError(Error, 'ERR_CRYPTO_ENGINE_UNKNOWN', `Engine "${engine}" was not found`);
}

function getMacs() {
  return [];
}

class X509Certificate {
  constructor() {
    throw cryptoNotImpl('X509Certificate');
  }
}

class DiffieHellman {
  constructor() {
    throw cryptoNotImpl('DiffieHellman');
  }
}

class DiffieHellmanGroup {
  constructor() {
    throw cryptoNotImpl('DiffieHellmanGroup');
  }
}

function Certificate() {
  if (!(this instanceof Certificate)) return new Certificate();
}
Certificate.exportChallenge = function exportChallenge() { throw cryptoNotImpl('Certificate.exportChallenge'); };
Certificate.exportPublicKey = function exportPublicKey() { throw cryptoNotImpl('Certificate.exportPublicKey'); };
Certificate.verifySpkac = function verifySpkac() { throw cryptoNotImpl('Certificate.verifySpkac'); };
Certificate.prototype.exportChallenge = Certificate.exportChallenge;
Certificate.prototype.exportPublicKey = Certificate.exportPublicKey;
Certificate.prototype.verifySpkac = Certificate.verifySpkac;

function createDiffieHellman() { throw cryptoNotImpl('createDiffieHellman'); }
function createDiffieHellmanGroup() { throw cryptoNotImpl('createDiffieHellmanGroup'); }
function getDiffieHellman() { throw cryptoNotImpl('getDiffieHellman'); }
function checkPrimeSync() { throw cryptoNotImpl('checkPrimeSync'); }
function checkPrime(_candidate, options, callback) {
  const cb = typeof options === 'function' ? options : callback;
  if (typeof cb === 'function') { nextTick(cb, cryptoNotImpl('checkPrime')); return; }
  throw cryptoNotImpl('checkPrime');
}
function generatePrimeSync() { throw cryptoNotImpl('generatePrimeSync'); }
function generatePrime(_size, options, callback) {
  const cb = typeof options === 'function' ? options : callback;
  if (typeof cb === 'function') { nextTick(cb, cryptoNotImpl('generatePrime')); return; }
  throw cryptoNotImpl('generatePrime');
}
function createMac() { throw cryptoNotImpl('createMac'); }
function encapsulate() { throw cryptoNotImpl('encapsulate'); }
function decapsulate() { throw cryptoNotImpl('decapsulate'); }
function parsePKCS12() { throw cryptoNotImpl('parsePKCS12'); }
function argon2Job(algorithm, parameters) {
  if (typeof algorithm !== 'string') {
    throw ERR_INVALID_ARG_TYPE('algorithm', 'string', algorithm);
  }
  if (algorithm !== 'argon2d' && algorithm !== 'argon2i' && algorithm !== 'argon2id') {
    throw ERR_INVALID_ARG_VALUE('algorithm', algorithm, 'must be argon2d, argon2i, or argon2id');
  }
  if (parameters === null || typeof parameters !== 'object') {
    throw ERR_INVALID_ARG_TYPE('parameters', 'Object', parameters);
  }
  const message = byteSource(parameters.message, 'parameters.message');
  const nonce = byteSource(parameters.nonce, 'parameters.nonce');
  const parallelism = parameters.parallelism;
  const tagLength = parameters.tagLength;
  const memory = parameters.memory;
  const passes = parameters.passes;
  validateInteger(parallelism, 'parameters.parallelism', 1, 64);
  validateInteger(tagLength, 'parameters.tagLength', 4, kHostMaxOutput);
  validateInteger(memory, 'parameters.memory', parallelism * 8, 256 * 1024);
  validateInteger(passes, 'parameters.passes', 1, 1024);
  if (nonce.byteLength < 8) {
    throw ERR_OUT_OF_RANGE('parameters.nonce', '>= 8', nonce.byteLength);
  }
  const secret = parameters.secret !== undefined ? byteSource(parameters.secret, 'parameters.secret') : new U8(0);
  const ad = parameters.associatedData !== undefined ? byteSource(parameters.associatedData, 'parameters.associatedData') : new U8(0);
  let rest;
  if (secret.byteLength === 0 && ad.byteLength === 0) {
    rest = nonce;
  } else {
    rest = Buffer.concat([nonce, secret, ad]);
  }
  return [
    jsonMeta([algorithm, parallelism, tagLength, memory, passes, nonce.byteLength, secret.byteLength]),
    orNull(message),
    orNull(rest),
  ];
}

function argon2Sync(algorithm, parameters) {
  const job = argon2Job(algorithm, parameters);
  return wrap(call(OP_ARGON2, null, job[0], job[1], job[2]));
}

function argon2(algorithm, parameters, callback) {
  validateFunction(callback, 'callback');
  const job = argon2Job(algorithm, parameters);
  runJob(OP_ARGON2, job, callback, wrap);
}

const cryptoObj = {
  Hash,
  Hmac,
  Cipheriv,
  Decipheriv,
  Sign,
  Verify,
  KeyObject,
  ECDH,
  Certificate,
  DiffieHellman,
  DiffieHellmanGroup,
  X509Certificate,
  constants,
  webcrypto,
  subtle,
  createHash,
  createHmac,
  hash,
  getHashes,
  getCiphers,
  getCipherInfo,
  getCurves,
  getFips,
  setFips,
  getMacs,
  secureHeapUsed,
  setEngine,
  randomBytes,
  randomFill,
  randomFillSync,
  randomUUID,
  randomUUIDv7,
  randomInt,
  getRandomValues,
  timingSafeEqual,
  pbkdf2,
  pbkdf2Sync,
  scrypt,
  scryptSync,
  hkdf,
  hkdfSync,
  argon2,
  argon2Sync,
  createCipheriv,
  createDecipheriv,
  createSecretKey,
  createPublicKey,
  createPrivateKey,
  generateKeyPair,
  generateKeyPairSync,
  generateKey,
  generateKeySync,
  diffieHellman,
  createECDH,
  createDiffieHellman,
  createDiffieHellmanGroup,
  getDiffieHellman,
  checkPrime,
  checkPrimeSync,
  generatePrime,
  generatePrimeSync,
  createMac,
  encapsulate,
  decapsulate,
  parsePKCS12,
  createSign,
  createVerify,
  sign,
  verify,
  publicEncrypt,
  privateDecrypt,
  privateEncrypt,
  publicDecrypt,
};

export default cryptoObj;
export {
  Hash,
  Hmac,
  Cipheriv,
  Decipheriv,
  Sign,
  Verify,
  KeyObject,
  ECDH,
  Certificate,
  DiffieHellman,
  DiffieHellmanGroup,
  X509Certificate,
  constants,
  webcrypto,
  subtle,
  createHash,
  createHmac,
  hash,
  getHashes,
  getCiphers,
  getCipherInfo,
  getCurves,
  getFips,
  setFips,
  getMacs,
  secureHeapUsed,
  setEngine,
  randomBytes,
  randomFill,
  randomFillSync,
  randomUUID,
  randomUUIDv7,
  randomInt,
  getRandomValues,
  timingSafeEqual,
  pbkdf2,
  pbkdf2Sync,
  scrypt,
  scryptSync,
  hkdf,
  hkdfSync,
  argon2,
  argon2Sync,
  createCipheriv,
  createDecipheriv,
  createSecretKey,
  createPublicKey,
  createPrivateKey,
  generateKeyPair,
  generateKeyPairSync,
  generateKey,
  generateKeySync,
  diffieHellman,
  createECDH,
  createDiffieHellman,
  createDiffieHellmanGroup,
  getDiffieHellman,
  checkPrime,
  checkPrimeSync,
  generatePrime,
  generatePrimeSync,
  createMac,
  encapsulate,
  decapsulate,
  parsePKCS12,
  createSign,
  createVerify,
  sign,
  verify,
  publicEncrypt,
  privateDecrypt,
  privateEncrypt,
  publicDecrypt,
};
