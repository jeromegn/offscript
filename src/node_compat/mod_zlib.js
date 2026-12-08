// node:zlib — gzip, deflate (zlib and raw), unzip and Brotli over the host's
// pure-Rust codecs (src/node_compat/zlib_host.rs).
//
// Host bridge (`__es`):
// - node_zlib_oneshot(kind, level, windowBits, maxOut, u8) → Uint8Array | -code
// - node_zlib_create(kind, level, windowBits, maxOut) → handle | -code
// - node_zlib_push(handle, flush, u8 | null) → Uint8Array | -code; an error or
//   a completed Z_FINISH releases the handle.
// - node_zlib_close(handle), node_zlib_crc32(init, u8) → int, node_last_error()
// - node_zlib_bind(u8), optional: lets the host learn the runtime's byte-array
//   type before any input arrives in linear memory.
//
// Output is bounded: without maxOutputLength the host stops at 64 MiB, and no
// request exceeds 256 MiB. As in Node.js, streams ignore maxOutputLength and
// have no total limit: the host bounds each push, and a decompressing stream
// feeds it at most kDecodeSlice input bytes per push. Streams process
// each write synchronously; the small Readable/Writable core below
// (MiniTransform) stands in for stream.Transform: ZlibBase only uses the
// Transform hooks (_transform, _flush, _destroy, push), so its base can become
// Transform without other changes.
import { StringDecoder } from 'node:string_decoder';

const core = __es.node_core;
const Buffer = core.Buffer;
const FastBuffer = core.FastBuffer;
const EventEmitter = core.EventEmitter;
const { makeNodeError, ERR_INVALID_ARG_TYPE, ERR_OUT_OF_RANGE } = core.errors;
const { validateFunction } = core.validators;
const nextTick = core.process.nextTick;
const kMaxLength = core.buffer.kMaxLength;

const U8 = Uint8Array;
const getTypedArrayTag = Object.getOwnPropertyDescriptor(
  Object.getPrototypeOf(U8.prototype), Symbol.toStringTag).get;
const isView = ArrayBuffer.isView;
const SAB = typeof SharedArrayBuffer === 'function' ? SharedArrayBuffer : null;
const ObjectDefineProperty = Object.defineProperty;
const NumberIsFinite = Number.isFinite;
const NumberIsNaN = Number.isNaN;
const NumberIsInteger = Number.isInteger;
const defer = typeof setImmediate === 'function' ? setImmediate : (fn) => queueMicrotask(fn);

// ---------------------------------------------------------------------------
// Host bridge.

function bridge(name) {
  const fn = __es[name];
  if (typeof fn === 'function') return fn;
  return function unavailable() {
    throw makeNodeError(Error, 'ERR_ZLIB_INITIALIZATION_FAILED', 'Initialization failed: node:zlib is unavailable');
  };
}
const hostOneshot = bridge('node_zlib_oneshot');
const hostCreate = bridge('node_zlib_create');
const hostPush = bridge('node_zlib_push');
const hostClose = bridge('node_zlib_close');
const hostCrc32 = bridge('node_zlib_crc32');
// Empty input: a zero-length view (the bridge passes the runtime's empty bytes).
const kEmpty = new U8(0);
if (typeof __es.node_zlib_bind === 'function') __es.node_zlib_bind(kEmpty);
const hostLastError = typeof __es.node_last_error === 'function' ? __es.node_last_error : () => null;

// Codec kinds and flush values of the host interface.
const K_GZIP = 0, K_GUNZIP = 1, K_DEFLATE = 2, K_INFLATE = 3, K_DEFLATE_RAW = 4, K_INFLATE_RAW = 5,
  K_UNZIP = 6, K_BROTLI_ENCODE = 7, K_BROTLI_DECODE = 8;
const H_FINISH = 4;
// Host error codes (negated in results).
const E_DATA = 1, E_LIMIT = 2, E_TRUNCATED = 3, E_ARGUMENT = 4, E_QUOTA = 5, E_CLOSED = 6,
  E_UNAVAILABLE = 7, E_NEED_DICT = 8, E_BROTLI = 9;
// Host output limits (zlib_host.rs DEFAULT_MAX_OUTPUT / HARD_MAX_OUTPUT).
const kDefaultMaxOutput = 64 * 1024 * 1024;
const kHardMaxOutput = 256 * 1024 * 1024;

// ---------------------------------------------------------------------------
// Constants (Node.js 24, without zstd).

const constants = {
  Z_NO_FLUSH: 0, Z_PARTIAL_FLUSH: 1, Z_SYNC_FLUSH: 2, Z_FULL_FLUSH: 3, Z_FINISH: 4, Z_BLOCK: 5,
  Z_OK: 0, Z_STREAM_END: 1, Z_NEED_DICT: 2, Z_ERRNO: -1, Z_STREAM_ERROR: -2, Z_DATA_ERROR: -3,
  Z_MEM_ERROR: -4, Z_BUF_ERROR: -5, Z_VERSION_ERROR: -6,
  Z_NO_COMPRESSION: 0, Z_BEST_SPEED: 1, Z_BEST_COMPRESSION: 9, Z_DEFAULT_COMPRESSION: -1,
  Z_FILTERED: 1, Z_HUFFMAN_ONLY: 2, Z_RLE: 3, Z_FIXED: 4, Z_DEFAULT_STRATEGY: 0, ZLIB_VERNUM: 4896,
  DEFLATE: 1, INFLATE: 2, GZIP: 3, GUNZIP: 4, DEFLATERAW: 5, INFLATERAW: 6, UNZIP: 7,
  BROTLI_DECODE: 8, BROTLI_ENCODE: 9,
  Z_MIN_WINDOWBITS: 8, Z_MAX_WINDOWBITS: 15, Z_DEFAULT_WINDOWBITS: 15,
  Z_MIN_CHUNK: 64, Z_MAX_CHUNK: Infinity, Z_DEFAULT_CHUNK: 16384,
  Z_MIN_MEMLEVEL: 1, Z_MAX_MEMLEVEL: 9, Z_DEFAULT_MEMLEVEL: 8,
  Z_MIN_LEVEL: -1, Z_MAX_LEVEL: 9, Z_DEFAULT_LEVEL: -1,
  BROTLI_OPERATION_PROCESS: 0, BROTLI_OPERATION_FLUSH: 1, BROTLI_OPERATION_FINISH: 2,
  BROTLI_OPERATION_EMIT_METADATA: 3,
  BROTLI_PARAM_MODE: 0, BROTLI_MODE_GENERIC: 0, BROTLI_MODE_TEXT: 1, BROTLI_MODE_FONT: 2,
  BROTLI_DEFAULT_MODE: 0, BROTLI_PARAM_QUALITY: 1, BROTLI_MIN_QUALITY: 0, BROTLI_MAX_QUALITY: 11,
  BROTLI_DEFAULT_QUALITY: 11, BROTLI_PARAM_LGWIN: 2, BROTLI_MIN_WINDOW_BITS: 10,
  BROTLI_MAX_WINDOW_BITS: 24, BROTLI_LARGE_MAX_WINDOW_BITS: 30, BROTLI_DEFAULT_WINDOW: 22,
  BROTLI_PARAM_LGBLOCK: 3, BROTLI_MIN_INPUT_BLOCK_BITS: 16, BROTLI_MAX_INPUT_BLOCK_BITS: 24,
  BROTLI_PARAM_DISABLE_LITERAL_CONTEXT_MODELING: 4, BROTLI_PARAM_SIZE_HINT: 5,
  BROTLI_PARAM_LARGE_WINDOW: 6, BROTLI_PARAM_NPOSTFIX: 7, BROTLI_PARAM_NDIRECT: 8,
  BROTLI_DECODER_RESULT_ERROR: 0, BROTLI_DECODER_RESULT_SUCCESS: 1,
  BROTLI_DECODER_RESULT_NEEDS_MORE_INPUT: 2, BROTLI_DECODER_RESULT_NEEDS_MORE_OUTPUT: 3,
  BROTLI_DECODER_PARAM_DISABLE_RING_BUFFER_REALLOCATION: 0, BROTLI_DECODER_PARAM_LARGE_WINDOW: 1,
  BROTLI_DECODER_NO_ERROR: 0, BROTLI_DECODER_SUCCESS: 1, BROTLI_DECODER_NEEDS_MORE_INPUT: 2,
  BROTLI_DECODER_NEEDS_MORE_OUTPUT: 3,
  BROTLI_DECODER_ERROR_FORMAT_EXUBERANT_NIBBLE: -1, BROTLI_DECODER_ERROR_FORMAT_RESERVED: -2,
  BROTLI_DECODER_ERROR_FORMAT_EXUBERANT_META_NIBBLE: -3,
  BROTLI_DECODER_ERROR_FORMAT_SIMPLE_HUFFMAN_ALPHABET: -4,
  BROTLI_DECODER_ERROR_FORMAT_SIMPLE_HUFFMAN_SAME: -5, BROTLI_DECODER_ERROR_FORMAT_CL_SPACE: -6,
  BROTLI_DECODER_ERROR_FORMAT_HUFFMAN_SPACE: -7,
  BROTLI_DECODER_ERROR_FORMAT_CONTEXT_MAP_REPEAT: -8,
  BROTLI_DECODER_ERROR_FORMAT_BLOCK_LENGTH_1: -9, BROTLI_DECODER_ERROR_FORMAT_BLOCK_LENGTH_2: -10,
  BROTLI_DECODER_ERROR_FORMAT_TRANSFORM: -11, BROTLI_DECODER_ERROR_FORMAT_DICTIONARY: -12,
  BROTLI_DECODER_ERROR_FORMAT_WINDOW_BITS: -13, BROTLI_DECODER_ERROR_FORMAT_PADDING_1: -14,
  BROTLI_DECODER_ERROR_FORMAT_PADDING_2: -15, BROTLI_DECODER_ERROR_FORMAT_DISTANCE: -16,
  BROTLI_DECODER_ERROR_FORMAT_BLOCK_SWITCH: -17, BROTLI_DECODER_ERROR_DICTIONARY_NOT_SET: -19,
  BROTLI_DECODER_ERROR_INVALID_ARGUMENTS: -20, BROTLI_DECODER_ERROR_ALLOC_CONTEXT_MODES: -21,
  BROTLI_DECODER_ERROR_ALLOC_TREE_GROUPS: -22, BROTLI_DECODER_ERROR_ALLOC_CONTEXT_MAP: -25,
  BROTLI_DECODER_ERROR_ALLOC_RING_BUFFER_1: -26, BROTLI_DECODER_ERROR_ALLOC_RING_BUFFER_2: -27,
  BROTLI_DECODER_ERROR_ALLOC_BLOCK_TYPE_TREES: -30, BROTLI_DECODER_ERROR_UNREACHABLE: -31,
};
Object.freeze(constants);

const codes = {
  Z_OK: 0, Z_STREAM_END: 1, Z_NEED_DICT: 2, Z_ERRNO: -1, Z_STREAM_ERROR: -2, Z_DATA_ERROR: -3,
  Z_MEM_ERROR: -4, Z_BUF_ERROR: -5, Z_VERSION_ERROR: -6,
};
for (const key of Object.keys(codes)) codes[codes[key]] = key;
Object.freeze(codes);

const { Z_NO_FLUSH, Z_BLOCK, Z_FINISH, Z_FULL_FLUSH, Z_MIN_CHUNK, Z_DEFAULT_CHUNK,
  Z_MIN_WINDOWBITS, Z_MAX_WINDOWBITS, Z_DEFAULT_WINDOWBITS, Z_MIN_LEVEL, Z_MAX_LEVEL,
  Z_DEFAULT_COMPRESSION, Z_MIN_MEMLEVEL, Z_MAX_MEMLEVEL, Z_DEFAULT_MEMLEVEL, Z_DEFAULT_STRATEGY,
  Z_FIXED, BROTLI_OPERATION_PROCESS, BROTLI_OPERATION_FLUSH, BROTLI_OPERATION_FINISH,
  BROTLI_OPERATION_EMIT_METADATA, BROTLI_PARAM_QUALITY, BROTLI_PARAM_LGWIN,
  BROTLI_PARAM_NDIRECT } = constants;

// ---------------------------------------------------------------------------
// Errors.

function zlibError(result, maxOutputLength) {
  const code = -result;
  const message = hostLastError();
  let error;
  switch (code) {
    case E_LIMIT:
      return makeNodeError(RangeError, 'ERR_BUFFER_TOO_LARGE',
        'Cannot create a Buffer larger than ' + maxOutputLength + ' bytes');
    case E_QUOTA:
    case E_UNAVAILABLE:
      error = makeNodeError(Error, 'ERR_ZLIB_INITIALIZATION_FAILED', 'Initialization failed');
      if (message) error.cause = message;
      return error;
    case E_TRUNCATED:
      error = new Error('unexpected end of file');
      error.errno = constants.Z_BUF_ERROR;
      error.code = 'Z_BUF_ERROR';
      return error;
    case E_NEED_DICT:
      error = new Error('Missing dictionary');
      error.errno = constants.Z_NEED_DICT;
      error.code = 'Z_NEED_DICT';
      return error;
    case E_BROTLI:
      error = new Error('Decompression failed');
      error.errno = constants.Z_DATA_ERROR;
      error.code = 'ERR_BROTLI_DECOMPRESSION_FAILED';
      return error;
    case E_ARGUMENT:
      error = new Error(message || 'invalid zlib parameters');
      error.errno = constants.Z_STREAM_ERROR;
      error.code = 'Z_STREAM_ERROR';
      return error;
    case E_CLOSED:
      return new Error('zlib binding closed');
    case E_DATA:
    default:
      error = new Error(message || 'invalid compressed data');
      error.errno = constants.Z_DATA_ERROR;
      error.code = 'Z_DATA_ERROR';
      return error;
  }
}

// ---------------------------------------------------------------------------
// Arguments.

// A non-shared Uint8Array over the bytes of a zlib input.
function toBytes(value, name) {
  let bytes;
  if (typeof value === 'string') return Buffer.from(value, 'utf8');
  if (isView(value)) {
    bytes = getTypedArrayTag.call(value) === 'Uint8Array'
      ? value : new U8(value.buffer, value.byteOffset, value.byteLength);
  } else if (value instanceof ArrayBuffer || (SAB !== null && value instanceof SAB)) {
    bytes = new U8(value);
  } else {
    throw ERR_INVALID_ARG_TYPE(name, ['string', 'Buffer', 'TypedArray', 'DataView', 'ArrayBuffer'], value);
  }
  // The host reads only unshared storage.
  if (SAB !== null && bytes.buffer instanceof SAB) bytes = new U8(bytes);
  return bytes;
}

// A Buffer over a host result, without copying.
function wrap(bytes) {
  return bytes instanceof FastBuffer ? bytes : new FastBuffer(bytes.buffer, bytes.byteOffset, bytes.byteLength);
}

function checkFiniteNumber(number, name) {
  if (number === undefined) return false;
  if (NumberIsFinite(number)) return true;
  if (NumberIsNaN(number)) return false;
  if (typeof number !== 'number') throw ERR_INVALID_ARG_TYPE(name, 'number', number);
  throw ERR_OUT_OF_RANGE(name, 'a finite number', number);
}

function checkRangesOrGetDefault(number, name, lower, upper, def) {
  if (!checkFiniteNumber(number, name)) return def;
  if (number < lower || number > upper) {
    throw ERR_OUT_OF_RANGE(name, '>= ' + lower + ' and <= ' + upper, number);
  }
  return number;
}

function isBrotli(kind) {
  return kind === K_BROTLI_ENCODE || kind === K_BROTLI_DECODE;
}

// Validated options of one codec (Node.js Zlib/Brotli constructors).
function parseOptions(kind, opts) {
  if (opts !== undefined && opts !== null && typeof opts !== 'object') {
    throw ERR_INVALID_ARG_TYPE('options', 'Object', opts);
  }
  opts = opts || {};
  const brotli = isBrotli(kind);
  let chunkSize = opts.chunkSize;
  if (!checkFiniteNumber(chunkSize, 'options.chunkSize')) chunkSize = Z_DEFAULT_CHUNK;
  else if (chunkSize < Z_MIN_CHUNK) throw ERR_OUT_OF_RANGE('options.chunkSize', '>= ' + Z_MIN_CHUNK, chunkSize);
  const flushMax = brotli ? BROTLI_OPERATION_EMIT_METADATA : Z_BLOCK;
  const flush = checkRangesOrGetDefault(opts.flush, 'options.flush', 0, flushMax,
    brotli ? BROTLI_OPERATION_PROCESS : Z_NO_FLUSH);
  const finishFlush = checkRangesOrGetDefault(opts.finishFlush, 'options.finishFlush', 0, flushMax,
    brotli ? BROTLI_OPERATION_FINISH : Z_FINISH);
  const maxOutputLength = checkRangesOrGetDefault(opts.maxOutputLength, 'options.maxOutputLength',
    1, kMaxLength, 0);
  let level = -1, windowBits = -1, memLevel = Z_DEFAULT_MEMLEVEL, strategy = Z_DEFAULT_STRATEGY;
  if (brotli) {
    const params = opts.params;
    if (params !== undefined && params !== null) {
      for (const origKey of Object.keys(params)) {
        const key = +origKey;
        if (NumberIsNaN(key) || key < 0 || key > BROTLI_PARAM_NDIRECT || !NumberIsInteger(key)) {
          throw makeNodeError(RangeError, 'ERR_BROTLI_INVALID_PARAM', origKey + ' is not a valid Brotli parameter');
        }
        const value = params[origKey];
        if (typeof value !== 'number' && typeof value !== 'boolean') {
          throw ERR_INVALID_ARG_TYPE('options.params[key]', 'number', value);
        }
        if (kind !== K_BROTLI_ENCODE) continue;
        if (key === BROTLI_PARAM_QUALITY) {
          if (!(value >= 0 && value <= 11)) throw initializationFailed();
          level = value | 0;
        } else if (key === BROTLI_PARAM_LGWIN) {
          if (!(value >= 10 && value <= 24)) throw initializationFailed();
          windowBits = value | 0;
        }
      }
    }
  } else {
    if ((opts.windowBits == null || opts.windowBits === 0) &&
        (kind === K_INFLATE || kind === K_GUNZIP || kind === K_UNZIP)) {
      windowBits = 0;
    } else {
      // { windowBits: 8 } is valid for deflate but not gzip.
      const min = Z_MIN_WINDOWBITS + (kind === K_GZIP ? 1 : 0);
      windowBits = checkRangesOrGetDefault(opts.windowBits, 'options.windowBits', min, Z_MAX_WINDOWBITS,
        Z_DEFAULT_WINDOWBITS);
    }
    level = checkRangesOrGetDefault(opts.level, 'options.level', Z_MIN_LEVEL, Z_MAX_LEVEL, Z_DEFAULT_COMPRESSION);
    memLevel = checkRangesOrGetDefault(opts.memLevel, 'options.memLevel', Z_MIN_MEMLEVEL, Z_MAX_MEMLEVEL,
      Z_DEFAULT_MEMLEVEL);
    strategy = checkRangesOrGetDefault(opts.strategy, 'options.strategy', Z_DEFAULT_STRATEGY, Z_FIXED,
      Z_DEFAULT_STRATEGY);
    const dictionary = opts.dictionary;
    if (dictionary !== undefined) {
      if (!isView(dictionary) && !(dictionary instanceof ArrayBuffer)) {
        throw ERR_INVALID_ARG_TYPE('options.dictionary', ['Buffer', 'TypedArray', 'DataView', 'ArrayBuffer'],
          dictionary);
      }
      // miniz has no preset dictionaries; a silently ignored one would
      // produce different bytes.
      if (dictionary.byteLength > 0) {
        const error = initializationFailed();
        error.cause = 'preset dictionaries are not supported';
        throw error;
      }
    }
  }
  return {
    kind, brotli, chunkSize, flush, finishFlush, level, windowBits, memLevel, strategy,
    // 0 lets the host apply its default limit.
    hostMax: maxOutputLength,
    maxOutputLength: Math.min(maxOutputLength || kDefaultMaxOutput, kHardMaxOutput),
    info: !!opts.info,
  };
}

function initializationFailed() {
  return makeNodeError(Error, 'ERR_ZLIB_INITIALIZATION_FAILED', 'Initialization failed');
}

// A zlib or Brotli flush value as the host's (0 none, 2 sync, 3 full, 4 finish).
function hostFlush(brotli, flag) {
  if (!brotli) return flag;
  if (flag === BROTLI_OPERATION_FLUSH) return 2;
  if (flag === BROTLI_OPERATION_FINISH) return H_FINISH;
  return 0;
}

// ---------------------------------------------------------------------------
// One-shot use (sync and callback APIs).

function processSync(cfg, bytes) {
  const finish = hostFlush(cfg.brotli, cfg.finishFlush);
  let result;
  if (finish === H_FINISH) {
    result = hostOneshot(cfg.kind, cfg.level, cfg.windowBits, cfg.hostMax, bytes);
  } else {
    // A non-finishing finishFlush (e.g. Z_SYNC_FLUSH to read a truncated
    // stream) runs on a stream context.
    const handle = hostCreate(cfg.kind, cfg.level, cfg.windowBits, cfg.hostMax);
    if (typeof handle === 'number') throw zlibError(handle, cfg.maxOutputLength);
    try {
      result = hostPush(handle, finish, bytes);
    } finally {
      hostClose(handle);
    }
  }
  if (typeof result === 'number') throw zlibError(result, cfg.maxOutputLength);
  return wrap(result);
}

function zlibBufferSync(Ctor, kind, buffer, opts) {
  const bytes = toBytes(buffer, 'buffer');
  const cfg = parseOptions(kind, opts);
  const result = processSync(cfg, bytes);
  if (cfg.info) return { buffer: result, engine: new Ctor(opts, kNoHandle) };
  return result;
}

function zlibBuffer(kind, buffer, opts, callback) {
  if (typeof opts === 'function') {
    callback = opts;
    opts = {};
  }
  validateFunction(callback, 'callback');
  const bytes = toBytes(buffer, 'buffer');
  const cfg = parseOptions(kind, opts);
  defer(() => {
    let result;
    try {
      result = processSync(cfg, bytes);
    } catch (error) {
      callback(error);
      return;
    }
    callback(null, result);
  });
}

// ---------------------------------------------------------------------------
// MiniTransform: the subset of stream.Transform the zlib streams need.

const kMini = Symbol('kMiniTransformState');
const kNoHandle = Symbol('kNoHandle');

function MiniTransform(opts) {
  EventEmitter.call(this, opts);
  const hwm = opts && NumberIsFinite(opts.highWaterMark) ? opts.highWaterMark : 65536;
  this[kMini] = {
    queue: [], head: 0, length: 0, hwm,
    flowing: null, scheduled: false, readRequested: false,
    ended: false, endEmitted: false,
    ending: false, finishEmitted: false,
    destroyed: false, closeEmitted: false, errored: null,
    needDrain: false, decoder: null, waiter: null, pipes: null,
  };
}
Object.setPrototypeOf(MiniTransform.prototype, EventEmitter.prototype);
Object.setPrototypeOf(MiniTransform, EventEmitter);

function scheduleFlow(stream) {
  const s = stream[kMini];
  if (s.scheduled) return;
  s.scheduled = true;
  nextTick(flow, stream);
}

function shiftChunk(s) {
  if (s.head === s.queue.length) return null;
  const chunk = s.queue[s.head];
  s.queue[s.head++] = undefined;
  if (s.head === s.queue.length) {
    s.queue = [];
    s.head = 0;
  } else if (s.head >= 1024 && s.head * 2 >= s.queue.length) {
    s.queue.splice(0, s.head);
    s.head = 0;
  }
  s.length -= chunk.length;
  return chunk;
}

function decodeChunk(s, chunk) {
  return s.decoder === null ? chunk : s.decoder.write(chunk);
}

function flow(stream) {
  const s = stream[kMini];
  s.scheduled = false;
  if (s.destroyed) return;
  while (s.flowing === true && s.head < s.queue.length && !s.destroyed) {
    const value = decodeChunk(s, shiftChunk(s));
    if (s.decoder === null || value.length > 0) stream.emit('data', value);
  }
  if (s.needDrain && s.length < s.hwm) {
    s.needDrain = false;
    stream.emit('drain');
  }
  if (s.waiter !== null) {
    const waiter = s.waiter;
    s.waiter = null;
    waiter();
  }
  if (s.ended && !s.endEmitted && s.head === s.queue.length && s.finishEmitted &&
      (s.flowing === true || s.readRequested) && !s.destroyed) {
    s.endEmitted = true;
    if (s.decoder !== null) {
      const tail = s.decoder.end();
      if (tail.length > 0 && s.flowing === true) stream.emit('data', tail);
    }
    stream.emit('end');
    maybeClose(stream);
  }
}

function maybeClose(stream) {
  const s = stream[kMini];
  // autoDestroy: both sides done.
  if (s.endEmitted && s.finishEmitted && !s.destroyed) stream.destroy();
}

MiniTransform.prototype.on = function on(type, listener) {
  const result = EventEmitter.prototype.on.call(this, type, listener);
  if (type === 'data' && this[kMini].flowing !== false) this.resume();
  return result;
};
MiniTransform.prototype.addListener = MiniTransform.prototype.on;

MiniTransform.prototype.push = function push(chunk) {
  const s = this[kMini];
  if (s.destroyed) return false;
  if (chunk === null) {
    s.ended = true;
  } else if (chunk.length > 0) {
    s.queue.push(chunk);
    s.length += chunk.length;
  }
  scheduleFlow(this);
  return s.length < s.hwm;
};

MiniTransform.prototype.read = function read() {
  const s = this[kMini];
  s.readRequested = true;
  const chunk = shiftChunk(s);
  if (chunk === null) {
    if (s.ended) scheduleFlow(this);
    return null;
  }
  if (s.needDrain || s.ended) scheduleFlow(this);
  return decodeChunk(s, chunk);
};

MiniTransform.prototype.pause = function pause() {
  const s = this[kMini];
  if (s.flowing !== false) {
    s.flowing = false;
    this.emit('pause');
  }
  return this;
};

MiniTransform.prototype.resume = function resume() {
  const s = this[kMini];
  if (s.flowing !== true) {
    s.flowing = true;
    this.emit('resume');
    scheduleFlow(this);
  }
  return this;
};

MiniTransform.prototype.isPaused = function isPaused() {
  return this[kMini].flowing === false;
};

MiniTransform.prototype.setEncoding = function setEncoding(encoding) {
  this[kMini].decoder = new StringDecoder(encoding);
  return this;
};

MiniTransform.prototype.cork = function cork() {};
MiniTransform.prototype.uncork = function uncork() {};

function writeError(stream, error, cb) {
  if (typeof cb === 'function') nextTick(cb, error);
  stream.destroy(error);
  return false;
}

MiniTransform.prototype.write = function write(chunk, encoding, cb) {
  const s = this[kMini];
  if (typeof encoding === 'function') {
    cb = encoding;
    encoding = null;
  }
  if (chunk === null) {
    throw makeNodeError(TypeError, 'ERR_STREAM_NULL_VALUES', 'May not write null values to stream');
  }
  if (typeof chunk === 'string') {
    chunk = Buffer.from(chunk, encoding || 'utf8');
  } else if (!isView(chunk) || getTypedArrayTag.call(chunk) !== 'Uint8Array') {
    throw ERR_INVALID_ARG_TYPE('chunk', ['string', 'Buffer', 'TypedArray', 'DataView'], chunk);
  }
  if (s.ending) {
    return writeError(this, makeNodeError(Error, 'ERR_STREAM_WRITE_AFTER_END', 'write after end'), cb);
  }
  if (s.destroyed) {
    return writeError(this, makeNodeError(Error, 'ERR_STREAM_DESTROYED',
      'Cannot call write after a stream was destroyed'), cb);
  }
  let failure = null;
  this._transform(chunk, encoding, (error, data) => {
    if (error) failure = error;
    else if (data !== undefined && data !== null) this.push(data);
  });
  if (failure !== null) return writeError(this, failure, cb);
  if (typeof cb === 'function') nextTick(cb, null);
  if (s.length >= s.hwm) {
    s.needDrain = true;
    return false;
  }
  return true;
};

MiniTransform.prototype.end = function end(chunk, encoding, cb) {
  const s = this[kMini];
  if (typeof chunk === 'function') {
    cb = chunk;
    chunk = null;
    encoding = null;
  } else if (typeof encoding === 'function') {
    cb = encoding;
    encoding = null;
  }
  if (chunk !== null && chunk !== undefined) this.write(chunk, encoding);
  if (typeof cb === 'function') {
    if (s.finishEmitted) nextTick(cb, null);
    else if (s.errored !== null || s.destroyed) nextTick(cb, s.errored);
    else this.once('finish', () => cb(null));
  }
  if (s.ending || s.destroyed) return this;
  s.ending = true;
  let failure = null;
  this._flush((error, data) => {
    if (error) failure = error;
    else if (data !== undefined && data !== null) this.push(data);
  });
  if (failure !== null) {
    this.destroy(failure);
    return this;
  }
  this.push(null);
  nextTick(emitFinish, this);
  return this;
};

function emitFinish(stream) {
  const s = stream[kMini];
  if (s.destroyed) return;
  s.finishEmitted = true;
  stream.emit('prefinish');
  stream.emit('finish');
  scheduleFlow(stream);
}

MiniTransform.prototype.destroy = function destroy(error, cb) {
  const s = this[kMini];
  if (s.destroyed) {
    if (typeof cb === 'function') nextTick(cb, s.errored);
    return this;
  }
  s.destroyed = true;
  this._destroy(error || null, (failure) => {
    if (failure) s.errored = failure;
    nextTick(emitClose, this, failure || null, cb);
  });
  return this;
};

function emitClose(stream, error, cb) {
  const s = stream[kMini];
  if (error) stream.emit('error', error);
  s.closeEmitted = true;
  stream.emit('close');
  if (typeof cb === 'function') cb(error);
  if (s.waiter !== null) {
    const waiter = s.waiter;
    s.waiter = null;
    waiter();
  }
}

MiniTransform.prototype._destroy = function _destroy(error, cb) {
  cb(error);
};

MiniTransform.prototype.pipe = function pipe(dest, options) {
  const src = this;
  const s = this[kMini];
  function ondata(chunk) {
    if (dest.write(chunk) === false) src.pause();
  }
  function ondrain() {
    src.resume();
  }
  function onend() {
    dest.end();
  }
  const entry = { dest, ondata, ondrain, onend: null };
  src.on('data', ondata);
  dest.on('drain', ondrain);
  if (!options || options.end !== false) {
    entry.onend = onend;
    src.once('end', onend);
  }
  (s.pipes || (s.pipes = [])).push(entry);
  if (typeof dest.emit === 'function') dest.emit('pipe', src);
  src.resume();
  return dest;
};

MiniTransform.prototype.unpipe = function unpipe(dest) {
  const s = this[kMini];
  if (s.pipes === null) return this;
  const keep = [];
  for (const entry of s.pipes) {
    if (dest === undefined || entry.dest === dest) {
      this.removeListener('data', entry.ondata);
      entry.dest.removeListener('drain', entry.ondrain);
      if (entry.onend !== null) this.removeListener('end', entry.onend);
      if (typeof entry.dest.emit === 'function') entry.dest.emit('unpipe', this);
    } else {
      keep.push(entry);
    }
  }
  s.pipes = keep.length > 0 ? keep : null;
  if (s.pipes === null) this.pause();
  return this;
};

MiniTransform.prototype[Symbol.asyncIterator] = function asyncIterator() {
  const stream = this;
  const s = this[kMini];
  s.readRequested = true;
  let error = null;
  stream.on('error', (e) => { error = e; });
  return {
    next() {
      return new Promise((resolve, reject) => {
        const attempt = () => {
          const value = stream.read();
          if (value !== null) return resolve({ value, done: false });
          const failure = error || s.errored;
          if (failure) return reject(failure);
          if (s.endEmitted || s.destroyed || (s.ended && s.head === s.queue.length && s.finishEmitted)) {
            return resolve({ value: undefined, done: true });
          }
          s.waiter = attempt;
        };
        attempt();
      });
    },
    return() {
      stream.destroy();
      return Promise.resolve({ value: undefined, done: true });
    },
    [Symbol.asyncIterator]() { return this; },
  };
};

function streamGetter(name, get) {
  ObjectDefineProperty(MiniTransform.prototype, name, { get, enumerable: false, configurable: true });
}
streamGetter('readable', function () { const s = this[kMini]; return !s.destroyed && !s.endEmitted; });
streamGetter('writable', function () { const s = this[kMini]; return !s.destroyed && !s.ending; });
streamGetter('destroyed', function () { return this[kMini].destroyed; });
streamGetter('closed', function () { return this[kMini].closeEmitted; });
streamGetter('errored', function () { return this[kMini].errored; });
streamGetter('writableEnded', function () { return this[kMini].ending; });
streamGetter('writableFinished', function () { return this[kMini].finishEmitted; });
streamGetter('writableNeedDrain', function () { return this[kMini].needDrain; });
streamGetter('writableLength', function () { return 0; });
streamGetter('writableHighWaterMark', function () { return this[kMini].hwm; });
streamGetter('writableObjectMode', function () { return false; });
streamGetter('readableEnded', function () { return this[kMini].endEmitted; });
streamGetter('readableFlowing', function () { return this[kMini].flowing; });
streamGetter('readableLength', function () { return this[kMini].length; });
streamGetter('readableHighWaterMark', function () { return this[kMini].hwm; });
streamGetter('readableObjectMode', function () { return false; });

// ---------------------------------------------------------------------------
// Zlib streams.

function ZlibBase(opts, kind, noHandle) {
  const cfg = parseOptions(kind, opts);
  MiniTransform.call(this, opts);
  this._cfg = cfg;
  this.bytesWritten = 0;
  this._chunkSize = cfg.chunkSize;
  this._defaultFlushFlag = cfg.flush;
  this._finishFlushFlag = cfg.finishFlush;
  this._defaultFullFlushFlag = cfg.brotli ? BROTLI_OPERATION_FLUSH : Z_FULL_FLUSH;
  this._maxOutputLength = cfg.maxOutputLength;
  this._level = cfg.level;
  this._strategy = cfg.strategy;
  this._decodes = kind === K_GUNZIP || kind === K_INFLATE || kind === K_INFLATE_RAW || kind === K_UNZIP ||
    kind === K_BROTLI_DECODE;
  this._handle = noHandle === kNoHandle ? null : createHandle(cfg);
}
Object.setPrototypeOf(ZlibBase.prototype, MiniTransform.prototype);
Object.setPrototypeOf(ZlibBase, MiniTransform);

// Streams ignore maxOutputLength (Node.js applies it to the convenience
// methods only); 0 lets the host bound each push by its default.
function createHandle(cfg) {
  const handle = hostCreate(cfg.kind, cfg.level, cfg.windowBits, 0);
  if (typeof handle === 'number') throw zlibError(handle, kDefaultMaxOutput);
  return handle;
}

ObjectDefineProperty(ZlibBase.prototype, 'bytesRead', {
  configurable: true, enumerable: true,
  get() { return this.bytesWritten; },
  set(value) { this.bytesWritten = value; },
});

ObjectDefineProperty(ZlibBase.prototype, '_closed', {
  configurable: true, enumerable: true,
  get() { return this._handle === null; },
});

// Decompressor input per push: deflate expands at most about 1032:1, so one
// push of 16 KiB produces at most about 16.5 MiB, whatever the write size.
const kDecodeSlice = 16384;

// Run the codec on `chunk` (or nothing) with a zlib/Brotli flush flag; the
// output Buffer, null when empty, or an array of Buffers when a large chunk
// was fed to a decompressor in slices.
function processChunk(self, chunk, flushFlag) {
  if (chunk === null || chunk.byteLength <= kDecodeSlice || !self._decodes) {
    return processSlice(self, chunk, hostFlush(self._cfg.brotli, flushFlag));
  }
  const parts = [];
  const length = chunk.byteLength;
  let at = 0;
  for (; length - at > kDecodeSlice; at += kDecodeSlice) {
    const output = processSlice(self, chunk.subarray(at, at + kDecodeSlice), 0);
    if (output !== null) parts.push(output);
  }
  const last = processSlice(self, chunk.subarray(at), hostFlush(self._cfg.brotli, flushFlag));
  if (last !== null) parts.push(last);
  return parts.length === 0 ? null : parts.length === 1 ? parts[0] : parts;
}

function processSlice(self, chunk, flush) {
  const handle = self._handle;
  if (handle === null) throw new Error('zlib binding closed');
  const result = hostPush(handle, flush, chunk !== null ? chunk : kEmpty);
  if (typeof result === 'number') {
    // The host released the context.
    self._handle = null;
    throw zlibError(result, kDefaultMaxOutput);
  }
  if (chunk !== null) self.bytesWritten += chunk.byteLength;
  if (flush === H_FINISH) self._handle = null;
  return result.byteLength > 0 ? wrap(result) : null;
}

// Emit output in chunkSize views (no copies).
function pushOutput(self, output) {
  if (output === null) return;
  if (!(output instanceof U8)) {
    for (let i = 0; i < output.length; i++) pushOutput(self, output[i]);
    return;
  }
  const size = self._chunkSize;
  if (output.length <= size) {
    self.push(output);
    return;
  }
  for (let at = 0; at < output.length; at += size) self.push(output.subarray(at, at + size));
}

ZlibBase.prototype._transform = function _transform(chunk, encoding, cb) {
  let output;
  try {
    output = processChunk(this, chunk, this._defaultFlushFlag);
  } catch (error) {
    cb(error);
    return;
  }
  pushOutput(this, output);
  cb();
};

ZlibBase.prototype._flush = function _flush(cb) {
  let output = null;
  if (this._handle !== null) {
    try {
      output = processChunk(this, null, this._finishFlushFlag);
    } catch (error) {
      cb(error);
      return;
    }
  }
  pushOutput(this, output);
  cb();
};

ZlibBase.prototype._destroy = function _destroy(error, cb) {
  if (this._handle !== null) {
    hostClose(this._handle);
    this._handle = null;
  }
  cb(error);
};

// Legacy synchronous entry point: the output of one chunk.
ZlibBase.prototype._processChunk = function _processChunk(chunk, flushFlag, cb) {
  const output = processChunk(this, chunk === null || chunk === undefined ? null : toBytes(chunk, 'chunk'),
    flushFlag);
  const result = output === null ? Buffer.alloc(0) : output instanceof U8 ? output : Buffer.concat(output);
  if (typeof cb === 'function') nextTick(cb, null, result);
  return result;
};

ZlibBase.prototype.flush = function flush(kind, callback) {
  if (typeof kind === 'function' || (kind === undefined && !callback)) {
    callback = kind;
    kind = this._defaultFullFlushFlag;
  }
  if (this.writableFinished) {
    if (typeof callback === 'function') nextTick(callback);
  } else if (this.writableEnded) {
    if (typeof callback === 'function') this.once('end', callback);
  } else if (this.destroyed) {
    if (typeof callback === 'function') nextTick(callback);
  } else {
    try {
      pushOutput(this, processChunk(this, null, kind));
    } catch (error) {
      this.destroy(error);
      return;
    }
    if (typeof callback === 'function') nextTick(callback);
  }
};

ZlibBase.prototype.close = function close(callback) {
  if (typeof callback === 'function') {
    if (this.closed) nextTick(callback);
    else this.once('close', callback);
  }
  this.destroy();
};

// Codec state is reset by replacing the host context.
ZlibBase.prototype.reset = function reset() {
  if (this._handle !== null) hostClose(this._handle);
  this._handle = null;
  this._handle = createHandle(this._cfg);
};

function Zlib(opts, kind, noHandle) {
  ZlibBase.call(this, opts, kind, noHandle);
}
Object.setPrototypeOf(Zlib.prototype, ZlibBase.prototype);
Object.setPrototypeOf(Zlib, ZlibBase);

// Level and strategy changes are validated and recorded; the running codec
// keeps its level (miniz cannot change it mid-stream).
Zlib.prototype.params = function params(level, strategy, callback) {
  checkRangesOrGetDefault(level, 'level', Z_MIN_LEVEL, Z_MAX_LEVEL);
  checkRangesOrGetDefault(strategy, 'strategy', Z_DEFAULT_STRATEGY, Z_FIXED);
  this._level = level;
  this._strategy = strategy;
  if (typeof callback === 'function') nextTick(callback);
};


function Brotli(opts, kind, noHandle) {
  ZlibBase.call(this, opts, kind, noHandle);
}
Object.setPrototypeOf(Brotli.prototype, ZlibBase.prototype);
Object.setPrototypeOf(Brotli, ZlibBase);

function Gzip(opts) {
  if (!new.target) return new Gzip(opts);
  Zlib.call(this, opts, K_GZIP, arguments[1]);
}
function Gunzip(opts) {
  if (!new.target) return new Gunzip(opts);
  Zlib.call(this, opts, K_GUNZIP, arguments[1]);
}
function Deflate(opts) {
  if (!new.target) return new Deflate(opts);
  Zlib.call(this, opts, K_DEFLATE, arguments[1]);
}
function Inflate(opts) {
  if (!new.target) return new Inflate(opts);
  Zlib.call(this, opts, K_INFLATE, arguments[1]);
}
function DeflateRaw(opts) {
  if (!new.target) return new DeflateRaw(opts);
  Zlib.call(this, opts, K_DEFLATE_RAW, arguments[1]);
}
function InflateRaw(opts) {
  if (!new.target) return new InflateRaw(opts);
  Zlib.call(this, opts, K_INFLATE_RAW, arguments[1]);
}
function Unzip(opts) {
  if (!new.target) return new Unzip(opts);
  Zlib.call(this, opts, K_UNZIP, arguments[1]);
}
function BrotliCompress(opts) {
  if (!new.target) return new BrotliCompress(opts);
  Brotli.call(this, opts, K_BROTLI_ENCODE, arguments[1]);
}
function BrotliDecompress(opts) {
  if (!new.target) return new BrotliDecompress(opts);
  Brotli.call(this, opts, K_BROTLI_DECODE, arguments[1]);
}
for (const C of [Gzip, Gunzip, Deflate, Inflate, DeflateRaw, InflateRaw, Unzip]) {
  Object.setPrototypeOf(C.prototype, Zlib.prototype);
  Object.setPrototypeOf(C, Zlib);
}
for (const C of [BrotliCompress, BrotliDecompress]) {
  Object.setPrototypeOf(C.prototype, Brotli.prototype);
  Object.setPrototypeOf(C, Brotli);
}

// ---------------------------------------------------------------------------
// Public functions.

const createGzip = (opts) => new Gzip(opts);
const createGunzip = (opts) => new Gunzip(opts);
const createDeflate = (opts) => new Deflate(opts);
const createInflate = (opts) => new Inflate(opts);
const createDeflateRaw = (opts) => new DeflateRaw(opts);
const createInflateRaw = (opts) => new InflateRaw(opts);
const createUnzip = (opts) => new Unzip(opts);
const createBrotliCompress = (opts) => new BrotliCompress(opts);
const createBrotliDecompress = (opts) => new BrotliDecompress(opts);

function gzipSync(buffer, opts) { return zlibBufferSync(Gzip, K_GZIP, buffer, opts); }
function gunzipSync(buffer, opts) { return zlibBufferSync(Gunzip, K_GUNZIP, buffer, opts); }
function deflateSync(buffer, opts) { return zlibBufferSync(Deflate, K_DEFLATE, buffer, opts); }
function inflateSync(buffer, opts) { return zlibBufferSync(Inflate, K_INFLATE, buffer, opts); }
function deflateRawSync(buffer, opts) { return zlibBufferSync(DeflateRaw, K_DEFLATE_RAW, buffer, opts); }
function inflateRawSync(buffer, opts) { return zlibBufferSync(InflateRaw, K_INFLATE_RAW, buffer, opts); }
function unzipSync(buffer, opts) { return zlibBufferSync(Unzip, K_UNZIP, buffer, opts); }
function brotliCompressSync(buffer, opts) {
  return zlibBufferSync(BrotliCompress, K_BROTLI_ENCODE, buffer, opts);
}
function brotliDecompressSync(buffer, opts) {
  return zlibBufferSync(BrotliDecompress, K_BROTLI_DECODE, buffer, opts);
}

function gzip(buffer, opts, callback) { zlibBuffer(K_GZIP, buffer, opts, callback); }
function gunzip(buffer, opts, callback) { zlibBuffer(K_GUNZIP, buffer, opts, callback); }
function deflate(buffer, opts, callback) { zlibBuffer(K_DEFLATE, buffer, opts, callback); }
function inflate(buffer, opts, callback) { zlibBuffer(K_INFLATE, buffer, opts, callback); }
function deflateRaw(buffer, opts, callback) { zlibBuffer(K_DEFLATE_RAW, buffer, opts, callback); }
function inflateRaw(buffer, opts, callback) { zlibBuffer(K_INFLATE_RAW, buffer, opts, callback); }
function unzip(buffer, opts, callback) { zlibBuffer(K_UNZIP, buffer, opts, callback); }
function brotliCompress(buffer, opts, callback) { zlibBuffer(K_BROTLI_ENCODE, buffer, opts, callback); }
function brotliDecompress(buffer, opts, callback) { zlibBuffer(K_BROTLI_DECODE, buffer, opts, callback); }

// Node.js 22 zlib.crc32(data[, value]).
function crc32(data, value = 0) {
  if (typeof data !== 'string' && !isView(data)) {
    throw ERR_INVALID_ARG_TYPE('data', ['Buffer', 'TypedArray', 'DataView', 'string'], data);
  }
  if (typeof value !== 'number') throw ERR_INVALID_ARG_TYPE('value', 'number', value);
  if (!NumberIsInteger(value)) throw ERR_OUT_OF_RANGE('value', 'an integer', value);
  if (value < 0 || value > 4294967295) throw ERR_OUT_OF_RANGE('value', '>= 0 and <= 4294967295', value);
  return hostCrc32(value | 0, toBytes(data, 'data')) >>> 0;
}

const zlib = {
  Gzip, Gunzip, Deflate, Inflate, DeflateRaw, InflateRaw, Unzip, BrotliCompress, BrotliDecompress,
  createGzip, createGunzip, createDeflate, createInflate, createDeflateRaw, createInflateRaw,
  createUnzip, createBrotliCompress, createBrotliDecompress,
  gzip, gzipSync, gunzip, gunzipSync, deflate, deflateSync, inflate, inflateSync,
  deflateRaw, deflateRawSync, inflateRaw, inflateRawSync, unzip, unzipSync,
  brotliCompress, brotliCompressSync, brotliDecompress, brotliDecompressSync,
  crc32, codes, constants,
};
// Legacy aliases: every non-Brotli constant, non-enumerable (as in Node.js).
for (const key of Object.keys(constants)) {
  if (key.startsWith('BROTLI')) continue;
  ObjectDefineProperty(zlib, key, { enumerable: false, value: constants[key], writable: false });
}

export default zlib;
export {
  Gzip, Gunzip, Deflate, Inflate, DeflateRaw, InflateRaw, Unzip, BrotliCompress, BrotliDecompress,
  createGzip, createGunzip, createDeflate, createInflate, createDeflateRaw, createInflateRaw,
  createUnzip, createBrotliCompress, createBrotliDecompress,
  gzip, gzipSync, gunzip, gunzipSync, deflate, deflateSync, inflate, inflateSync,
  deflateRaw, deflateRawSync, inflateRaw, inflateRawSync, unzip, unzipSync,
  brotliCompress, brotliCompressSync, brotliDecompress, brotliDecompressSync,
  crc32, codes, constants,
};
// Legacy Z_* aliases as named exports too.
export {
  Z_NO_FLUSH, Z_BLOCK, Z_FINISH, Z_FULL_FLUSH, Z_MIN_CHUNK, Z_DEFAULT_CHUNK, Z_MIN_WINDOWBITS,
  Z_MAX_WINDOWBITS, Z_DEFAULT_WINDOWBITS, Z_MIN_LEVEL, Z_MAX_LEVEL, Z_DEFAULT_COMPRESSION,
  Z_MIN_MEMLEVEL, Z_MAX_MEMLEVEL, Z_DEFAULT_MEMLEVEL, Z_DEFAULT_STRATEGY, Z_FIXED,
};
export const {
  Z_PARTIAL_FLUSH, Z_SYNC_FLUSH, Z_OK, Z_STREAM_END, Z_NEED_DICT, Z_ERRNO, Z_STREAM_ERROR,
  Z_DATA_ERROR, Z_MEM_ERROR, Z_BUF_ERROR, Z_VERSION_ERROR, Z_NO_COMPRESSION, Z_BEST_SPEED,
  Z_BEST_COMPRESSION, Z_FILTERED, Z_HUFFMAN_ONLY, Z_RLE, ZLIB_VERNUM, Z_MAX_CHUNK, Z_DEFAULT_LEVEL,
} = constants;
