// node:zlib — gzip, deflate (zlib and raw), unzip, Brotli, and Zstd over the
// host's codecs (src/node_compat/zlib_host.rs).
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
// feeds it at most kDecodeSlice input bytes per push. The streams are
// stream.Transform instances (autoDestroy, as in Node.js) that process each
// write synchronously; flush() queues a zero-length write carrying its flag,
// so it runs after earlier writes.
import { Transform, finished } from 'node:stream';

const core = __es.node_core;
const Buffer = core.Buffer;
const FastBuffer = core.FastBuffer;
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
  K_UNZIP = 6, K_BROTLI_ENCODE = 7, K_BROTLI_DECODE = 8, K_ZSTD_ENCODE = 9, K_ZSTD_DECODE = 10;
const H_FINISH = 4;
// Host error codes (negated in results).
const E_DATA = 1, E_LIMIT = 2, E_TRUNCATED = 3, E_ARGUMENT = 4, E_QUOTA = 5, E_CLOSED = 6,
  E_UNAVAILABLE = 7, E_NEED_DICT = 8, E_BROTLI = 9;
// Host output limits (zlib_host.rs DEFAULT_MAX_OUTPUT / HARD_MAX_OUTPUT).
const kDefaultMaxOutput = 64 * 1024 * 1024;
const kHardMaxOutput = 256 * 1024 * 1024;

// ---------------------------------------------------------------------------
// Constants (Node.js 24, including Brotli and Zstd).

const constants = {
  Z_NO_FLUSH: 0, Z_PARTIAL_FLUSH: 1, Z_SYNC_FLUSH: 2, Z_FULL_FLUSH: 3, Z_FINISH: 4, Z_BLOCK: 5,
  Z_OK: 0, Z_STREAM_END: 1, Z_NEED_DICT: 2, Z_ERRNO: -1, Z_STREAM_ERROR: -2, Z_DATA_ERROR: -3,
  Z_MEM_ERROR: -4, Z_BUF_ERROR: -5, Z_VERSION_ERROR: -6,
  Z_NO_COMPRESSION: 0, Z_BEST_SPEED: 1, Z_BEST_COMPRESSION: 9, Z_DEFAULT_COMPRESSION: -1,
  Z_FILTERED: 1, Z_HUFFMAN_ONLY: 2, Z_RLE: 3, Z_FIXED: 4, Z_DEFAULT_STRATEGY: 0, ZLIB_VERNUM: 4896,
  DEFLATE: 1, INFLATE: 2, GZIP: 3, GUNZIP: 4, DEFLATERAW: 5, INFLATERAW: 6, UNZIP: 7,
  BROTLI_DECODE: 8, BROTLI_ENCODE: 9, ZSTD_COMPRESS: 10, ZSTD_DECOMPRESS: 11,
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
  ZSTD_e_continue: 0, ZSTD_e_flush: 1, ZSTD_e_end: 2,
  ZSTD_fast: 1, ZSTD_dfast: 2, ZSTD_greedy: 3, ZSTD_lazy: 4, ZSTD_lazy2: 5,
  ZSTD_btlazy2: 6, ZSTD_btopt: 7, ZSTD_btultra: 8, ZSTD_btultra2: 9,
  ZSTD_c_compressionLevel: 100, ZSTD_c_windowLog: 101, ZSTD_c_hashLog: 102,
  ZSTD_c_chainLog: 103, ZSTD_c_searchLog: 104, ZSTD_c_minMatch: 105,
  ZSTD_c_targetLength: 106, ZSTD_c_strategy: 107,
  ZSTD_c_enableLongDistanceMatching: 160, ZSTD_c_ldmHashLog: 161,
  ZSTD_c_ldmMinMatch: 162, ZSTD_c_ldmBucketSizeLog: 163, ZSTD_c_ldmHashRateLog: 164,
  ZSTD_c_contentSizeFlag: 200, ZSTD_c_checksumFlag: 201, ZSTD_c_dictIDFlag: 202,
  ZSTD_c_nbWorkers: 400, ZSTD_c_jobSize: 401, ZSTD_c_overlapLog: 402,
  ZSTD_d_windowLogMax: 100,
  ZSTD_CLEVEL_DEFAULT: 3,
  ZSTD_error_no_error: 0, ZSTD_error_GENERIC: 1, ZSTD_error_prefix_unknown: 10,
  ZSTD_error_version_unsupported: 12, ZSTD_error_frameParameter_unsupported: 14,
  ZSTD_error_frameParameter_windowTooLarge: 16, ZSTD_error_corruption_detected: 20,
  ZSTD_error_checksum_wrong: 22, ZSTD_error_literals_headerWrong: 24,
  ZSTD_error_dictionary_corrupted: 30, ZSTD_error_dictionary_wrong: 32,
  ZSTD_error_dictionaryCreation_failed: 34, ZSTD_error_parameter_unsupported: 40,
  ZSTD_error_parameter_combination_unsupported: 41, ZSTD_error_parameter_outOfBound: 42,
  ZSTD_error_tableLog_tooLarge: 44, ZSTD_error_maxSymbolValue_tooLarge: 46,
  ZSTD_error_maxSymbolValue_tooSmall: 48, ZSTD_error_stabilityCondition_notRespected: 50,
  ZSTD_error_stage_wrong: 60, ZSTD_error_init_missing: 62,
  ZSTD_error_memory_allocation: 64, ZSTD_error_workSpace_tooSmall: 66,
  ZSTD_error_dstSize_tooSmall: 70, ZSTD_error_srcSize_wrong: 72,
  ZSTD_error_dstBuffer_null: 74, ZSTD_error_noForwardProgress_destFull: 80,
  ZSTD_error_noForwardProgress_inputEmpty: 82,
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
  BROTLI_PARAM_NDIRECT, ZSTD_e_continue, ZSTD_e_flush, ZSTD_e_end, ZSTD_CLEVEL_DEFAULT,
  ZSTD_c_compressionLevel, ZSTD_c_windowLog, ZSTD_d_windowLogMax } = constants;

const ZSTD_C_PARAMS = new Set([
  100, 101, 102, 103, 104, 105, 106, 107,
  160, 161, 162, 163, 164,
  200, 201, 202,
  400, 401, 402,
]);
const ZSTD_D_PARAMS = new Set([100]);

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

function isZstd(kind) {
  return kind === K_ZSTD_ENCODE || kind === K_ZSTD_DECODE;
}

// Validated options of one codec (Node.js Zlib/Brotli/Zstd constructors).
function parseOptions(kind, opts) {
  if (opts !== undefined && opts !== null && typeof opts !== 'object') {
    throw ERR_INVALID_ARG_TYPE('options', 'Object', opts);
  }
  opts = opts || {};
  const brotli = isBrotli(kind);
  const zstd = isZstd(kind);
  let chunkSize = opts.chunkSize;
  if (!checkFiniteNumber(chunkSize, 'options.chunkSize')) chunkSize = Z_DEFAULT_CHUNK;
  else if (chunkSize < Z_MIN_CHUNK) throw ERR_OUT_OF_RANGE('options.chunkSize', '>= ' + Z_MIN_CHUNK, chunkSize);
  const flushMax = brotli ? BROTLI_OPERATION_EMIT_METADATA : zstd ? ZSTD_e_end : Z_BLOCK;
  const flush = checkRangesOrGetDefault(opts.flush, 'options.flush', 0, flushMax,
    brotli ? BROTLI_OPERATION_PROCESS : zstd ? ZSTD_e_continue : Z_NO_FLUSH);
  const finishFlush = checkRangesOrGetDefault(opts.finishFlush, 'options.finishFlush', 0, flushMax,
    brotli ? BROTLI_OPERATION_FINISH : zstd ? ZSTD_e_end : Z_FINISH);
  const maxOutputLength = checkRangesOrGetDefault(opts.maxOutputLength, 'options.maxOutputLength',
    1, kMaxLength, 0);
  let level = zstd ? ZSTD_CLEVEL_DEFAULT : -1;
  let windowBits = -1, memLevel = Z_DEFAULT_MEMLEVEL, strategy = Z_DEFAULT_STRATEGY;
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
  } else if (zstd) {
    const params = opts.params;
    const validSet = kind === K_ZSTD_ENCODE ? ZSTD_C_PARAMS : ZSTD_D_PARAMS;
    if (params !== undefined && params !== null) {
      for (const origKey of Object.keys(params)) {
        const key = +origKey;
        if (NumberIsNaN(key) || !NumberIsInteger(key) || !validSet.has(key)) {
          throw makeNodeError(RangeError, 'ERR_ZSTD_INVALID_PARAM', origKey + ' is not a valid zstd parameter');
        }
        const value = params[origKey];
        if (typeof value !== 'number' && typeof value !== 'boolean') {
          throw ERR_INVALID_ARG_TYPE('options.params[key]', 'number', value);
        }
        const num = typeof value === 'boolean' ? (value ? 1 : 0) : (value | 0);
        if (kind === K_ZSTD_ENCODE) {
          if (key === ZSTD_c_compressionLevel) {
            level = num < -131072 ? -131072 : num > 22 ? 22 : num;
          } else if (key === ZSTD_c_windowLog) {
            if (num !== 0 && !(num >= 10 && num <= 27)) throw initializationFailed();
            windowBits = num === 0 ? -1 : num;
          }
        } else if (key === ZSTD_d_windowLogMax) {
          if (num !== 0 && !(num >= 10 && num <= 27)) throw initializationFailed();
          windowBits = num === 0 ? -1 : num;
        }
      }
    }
    const dictionary = opts.dictionary;
    if (dictionary !== undefined) {
      if (!isView(dictionary) && !(dictionary instanceof ArrayBuffer)) {
        throw ERR_INVALID_ARG_TYPE('options.dictionary', ['Buffer', 'TypedArray', 'DataView', 'ArrayBuffer'],
          dictionary);
      }
      if (dictionary.byteLength > 0) {
        const error = initializationFailed();
        error.cause = 'preset dictionaries are not supported';
        throw error;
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
    kind, brotli, zstd, chunkSize, flush, finishFlush, level, windowBits, memLevel, strategy,
    // 0 lets the host apply its default limit.
    hostMax: maxOutputLength,
    maxOutputLength: Math.min(maxOutputLength || kDefaultMaxOutput, kHardMaxOutput),
    info: !!opts.info,
  };
}

function initializationFailed() {
  return makeNodeError(Error, 'ERR_ZLIB_INITIALIZATION_FAILED', 'Initialization failed');
}

// A zlib, Brotli, or Zstd flush value as the host's (0 none, 2 sync, 3 full, 4 finish).
function hostFlush(cfg, flag) {
  if (!cfg.brotli && !cfg.zstd) return flag;
  if (flag === 1) return 2;
  if (flag === 2) return H_FINISH;
  return 0;
}

// ---------------------------------------------------------------------------
// One-shot use (sync and callback APIs).

function processSync(cfg, bytes) {
  const finish = hostFlush(cfg, cfg.finishFlush);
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

const kNoHandle = Symbol('kNoHandle');
// Zero-length writes carrying a flush flag (ZlibBase#flush), in write order.
const kFlushFlag = Symbol('kFlushFlag');
const kFlushBuffers = [];
const kEmptyBuffer = Buffer.alloc(0);
// Flush flags from least to most flushing (zlib and Brotli share the order).
const flushiness = [];
{
  const order = [Z_NO_FLUSH, Z_BLOCK, constants.Z_PARTIAL_FLUSH, constants.Z_SYNC_FLUSH, Z_FULL_FLUSH, Z_FINISH];
  for (let i = 0; i < order.length; i++) flushiness[order[i]] = i;
}
function maxFlush(a, b) {
  return flushiness[a] > flushiness[b] ? a : b;
}
for (let flag = 0; flag <= 5; flag++) {
  kFlushBuffers[flag] = Buffer.alloc(0);
  kFlushBuffers[flag][kFlushFlag] = flag;
}

// ---------------------------------------------------------------------------
// Zlib streams.

function ZlibBase(opts, kind, noHandle) {
  const cfg = parseOptions(kind, opts);
  Reflect.apply(Transform, this, [{ autoDestroy: true, ...opts }]);
  this._cfg = cfg;
  this.bytesWritten = 0;
  this._chunkSize = cfg.chunkSize;
  this._defaultFlushFlag = cfg.flush;
  this._finishFlushFlag = cfg.finishFlush;
  this._defaultFullFlushFlag = cfg.brotli ? BROTLI_OPERATION_FLUSH : cfg.zstd ? ZSTD_e_flush : Z_FULL_FLUSH;
  this._maxOutputLength = cfg.maxOutputLength;
  this._level = cfg.level;
  this._strategy = cfg.strategy;
  this._decodes = kind === K_GUNZIP || kind === K_INFLATE || kind === K_INFLATE_RAW || kind === K_UNZIP ||
    kind === K_BROTLI_DECODE || kind === K_ZSTD_DECODE;
  this._rawHandle = noHandle === kNoHandle ? null : createHandle(cfg);
  this._handleShim = null;
  this._lazyOutBuffer = null;
  this._outOffset = 0;
  this._hadError = false;
}
Object.setPrototypeOf(ZlibBase.prototype, Transform.prototype);
Object.setPrototypeOf(ZlibBase, Transform);

// Streams ignore maxOutputLength (Node.js applies it to the convenience
// methods only); 0 lets the host bound each push by its default.
function createHandle(cfg) {
  const handle = hostCreate(cfg.kind, cfg.level, cfg.windowBits, 0);
  if (typeof handle === 'number') throw zlibError(handle, kDefaultMaxOutput);
  return handle;
}

// Lazy compatibility wrapper for packages (e.g. pngjs) that access Node's
// internal zlib._handle.writeSync / _handle.close / _outBuffer directly.
function makeHandleShim(self) {
  let pending = null;
  let pendingOff = 0;
  return {
    writeSync(flushFlag, inBuf, inOff, inLen, outBuf, outOff, outLen) {
      if (pending === null && self._rawHandle !== null) {
        const slice = inBuf && inLen > 0
          ? toBytes(inBuf, 'chunk').subarray(inOff, inOff + inLen)
          : kEmpty;
        const hf = hostFlush(self._cfg, flushFlag);
        const result = hostPush(self._rawHandle, hf, slice);
        if (typeof result === 'number') {
          self._rawHandle = null;
          self._hadError = true;
          self.emit('error', zlibError(result, kDefaultMaxOutput));
          return [0, outLen];
        }
        self.bytesWritten += slice.byteLength;
        if (hf === H_FINISH) self._rawHandle = null;
        if (result.byteLength > 0) {
          pending = result;
          pendingOff = 0;
        }
      }
      const avail = pending !== null ? pending.byteLength - pendingOff : 0;
      const take = avail < outLen ? avail : outLen;
      if (take > 0) {
        outBuf.set(pending.subarray(pendingOff, pendingOff + take), outOff);
        pendingOff += take;
      }
      if (pending !== null && pendingOff >= pending.byteLength) {
        pending = null;
        pendingOff = 0;
      }
      return [0, outLen - take];
    },
    close() {
      pending = null;
      pendingOff = 0;
      if (self._rawHandle !== null) {
        hostClose(self._rawHandle);
        self._rawHandle = null;
      }
      self._handleShim = null;
    },
  };
}

ObjectDefineProperty(ZlibBase.prototype, '_handle', {
  configurable: true, enumerable: false,
  get() {
    if (this._handleShim !== null) return this._handleShim;
    if (this._rawHandle === null) return null;
    this._handleShim = makeHandleShim(this);
    return this._handleShim;
  },
  set(value) {
    if (value === null || value === undefined) {
      this._rawHandle = null;
      this._handleShim = null;
    } else {
      this._handleShim = value;
    }
  },
});

ObjectDefineProperty(ZlibBase.prototype, '_outBuffer', {
  configurable: true, enumerable: false,
  get() {
    if (this._lazyOutBuffer === null) this._lazyOutBuffer = Buffer.allocUnsafe(this._chunkSize);
    return this._lazyOutBuffer;
  },
  set(value) {
    this._lazyOutBuffer = value;
  },
});

ObjectDefineProperty(ZlibBase.prototype, 'bytesRead', {
  configurable: true, enumerable: true,
  get() { return this.bytesWritten; },
  set(value) { this.bytesWritten = value; },
});

ObjectDefineProperty(ZlibBase.prototype, '_closed', {
  configurable: true, enumerable: true,
  get() { return this._rawHandle === null; },
});

// Decompressor input per push: deflate expands at most about 1032:1, so one
// push of 16 KiB produces at most about 16.5 MiB, whatever the write size.
const kDecodeSlice = 16384;

// Run the codec on `chunk` (or nothing) with a zlib/Brotli flush flag; the
// output Buffer, null when empty, or an array of Buffers when a large chunk
// was fed to a decompressor in slices.
function processChunk(self, chunk, flushFlag) {
  if (chunk === null || chunk.byteLength <= kDecodeSlice || !self._decodes) {
    return processSlice(self, chunk, hostFlush(self._cfg, flushFlag));
  }
  const parts = [];
  const length = chunk.byteLength;
  let at = 0;
  for (; length - at > kDecodeSlice; at += kDecodeSlice) {
    const output = processSlice(self, chunk.subarray(at, at + kDecodeSlice), 0);
    if (output !== null) parts.push(output);
  }
  const last = processSlice(self, chunk.subarray(at), hostFlush(self._cfg, flushFlag));
  if (last !== null) parts.push(last);
  return parts.length === 0 ? null : parts.length === 1 ? parts[0] : parts;
}

function processSlice(self, chunk, flush) {
  const handle = self._rawHandle;
  if (handle === null) throw new Error('zlib binding closed');
  const result = hostPush(handle, flush, chunk !== null ? chunk : kEmpty);
  if (typeof result === 'number') {
    // The host released the context.
    self._rawHandle = null;
    self._handleShim = null;
    throw zlibError(result, kDefaultMaxOutput);
  }
  if (chunk !== null) self.bytesWritten += chunk.byteLength;
  if (flush === H_FINISH) {
    self._rawHandle = null;
    self._handleShim = null;
  }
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
  let flushFlag = this._defaultFlushFlag;
  // A flush() request: a zero-length chunk carrying its flag.
  if (typeof chunk[kFlushFlag] === 'number') flushFlag = chunk[kFlushFlag];
  // The last chunk also applies the finish flag.
  if (this.writableEnded && this.writableLength === chunk.byteLength) {
    flushFlag = maxFlush(flushFlag, this._finishFlushFlag);
  }
  let output = null;
  if (this._rawHandle !== null) {
    try {
      output = processChunk(this, chunk.byteLength === 0 ? null : chunk, flushFlag);
    } catch (error) {
      cb(error);
      return;
    }
  }
  pushOutput(this, output);
  cb();
};

ZlibBase.prototype._flush = function _flush(cb) {
  this._transform(kEmptyBuffer, '', cb);
};

ZlibBase.prototype._final = function _final(cb) {
  cb();
};

ZlibBase.prototype._destroy = function _destroy(error, cb) {
  if (this._rawHandle !== null) {
    hostClose(this._rawHandle);
    this._rawHandle = null;
  }
  this._handleShim = null;
  this._lazyOutBuffer = null;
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
  } else {
    this.write(kFlushBuffers[kind] || kFlushBuffers[this._defaultFullFlushFlag], '', callback);
  }
};

ZlibBase.prototype.close = function close(callback) {
  if (typeof callback === 'function') finished(this, callback);
  this.destroy();
};

// Codec state is reset by replacing the host context.
ZlibBase.prototype.reset = function reset() {
  if (this._rawHandle !== null) hostClose(this._rawHandle);
  this._rawHandle = null;
  this._handleShim = null;
  this._rawHandle = createHandle(this._cfg);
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

function Zstd(opts, kind, noHandle) {
  ZlibBase.call(this, opts, kind, noHandle);
}
Object.setPrototypeOf(Zstd.prototype, ZlibBase.prototype);
Object.setPrototypeOf(Zstd, ZlibBase);

function Gzip(opts) {
  if (!(this instanceof Gzip)) return new Gzip(opts);
  Zlib.call(this, opts, K_GZIP, arguments[1]);
}
function Gunzip(opts) {
  if (!(this instanceof Gunzip)) return new Gunzip(opts);
  Zlib.call(this, opts, K_GUNZIP, arguments[1]);
}
function Deflate(opts) {
  if (!(this instanceof Deflate)) return new Deflate(opts);
  Zlib.call(this, opts, K_DEFLATE, arguments[1]);
}
function Inflate(opts) {
  if (!(this instanceof Inflate)) return new Inflate(opts);
  Zlib.call(this, opts, K_INFLATE, arguments[1]);
}
function DeflateRaw(opts) {
  if (!(this instanceof DeflateRaw)) return new DeflateRaw(opts);
  Zlib.call(this, opts, K_DEFLATE_RAW, arguments[1]);
}
function InflateRaw(opts) {
  if (!(this instanceof InflateRaw)) return new InflateRaw(opts);
  Zlib.call(this, opts, K_INFLATE_RAW, arguments[1]);
}
function Unzip(opts) {
  if (!(this instanceof Unzip)) return new Unzip(opts);
  Zlib.call(this, opts, K_UNZIP, arguments[1]);
}
function BrotliCompress(opts) {
  if (!(this instanceof BrotliCompress)) return new BrotliCompress(opts);
  Brotli.call(this, opts, K_BROTLI_ENCODE, arguments[1]);
}
function BrotliDecompress(opts) {
  if (!(this instanceof BrotliDecompress)) return new BrotliDecompress(opts);
  Brotli.call(this, opts, K_BROTLI_DECODE, arguments[1]);
}
function ZstdCompress(opts) {
  if (!(this instanceof ZstdCompress)) return new ZstdCompress(opts);
  Zstd.call(this, opts, K_ZSTD_ENCODE, arguments[1]);
}
function ZstdDecompress(opts) {
  if (!(this instanceof ZstdDecompress)) return new ZstdDecompress(opts);
  Zstd.call(this, opts, K_ZSTD_DECODE, arguments[1]);
}
for (const C of [Gzip, Gunzip, Deflate, Inflate, DeflateRaw, InflateRaw, Unzip]) {
  Object.setPrototypeOf(C.prototype, Zlib.prototype);
  Object.setPrototypeOf(C, Zlib);
}
for (const C of [BrotliCompress, BrotliDecompress]) {
  Object.setPrototypeOf(C.prototype, Brotli.prototype);
  Object.setPrototypeOf(C, Brotli);
}
for (const C of [ZstdCompress, ZstdDecompress]) {
  Object.setPrototypeOf(C.prototype, Zstd.prototype);
  Object.setPrototypeOf(C, Zstd);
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
const createZstdCompress = (opts) => new ZstdCompress(opts);
const createZstdDecompress = (opts) => new ZstdDecompress(opts);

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
function zstdCompressSync(buffer, opts) {
  return zlibBufferSync(ZstdCompress, K_ZSTD_ENCODE, buffer, opts);
}
function zstdDecompressSync(buffer, opts) {
  return zlibBufferSync(ZstdDecompress, K_ZSTD_DECODE, buffer, opts);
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
function zstdCompress(buffer, opts, callback) { zlibBuffer(K_ZSTD_ENCODE, buffer, opts, callback); }
function zstdDecompress(buffer, opts, callback) { zlibBuffer(K_ZSTD_DECODE, buffer, opts, callback); }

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
  Gzip, Gunzip, Deflate, Inflate, DeflateRaw, InflateRaw, Unzip,
  BrotliCompress, BrotliDecompress, ZstdCompress, ZstdDecompress,
  createGzip, createGunzip, createDeflate, createInflate, createDeflateRaw, createInflateRaw,
  createUnzip, createBrotliCompress, createBrotliDecompress,
  createZstdCompress, createZstdDecompress,
  gzip, gzipSync, gunzip, gunzipSync, deflate, deflateSync, inflate, inflateSync,
  deflateRaw, deflateRawSync, inflateRaw, inflateRawSync, unzip, unzipSync,
  brotliCompress, brotliCompressSync, brotliDecompress, brotliDecompressSync,
  zstdCompress, zstdCompressSync, zstdDecompress, zstdDecompressSync,
  crc32, codes, constants,
};
// Legacy aliases: every non-Brotli constant, non-enumerable (as in Node.js).
for (const key of Object.keys(constants)) {
  if (key.startsWith('BROTLI')) continue;
  ObjectDefineProperty(zlib, key, { enumerable: false, value: constants[key], writable: false });
}

export default zlib;
export {
  Gzip, Gunzip, Deflate, Inflate, DeflateRaw, InflateRaw, Unzip,
  BrotliCompress, BrotliDecompress, ZstdCompress, ZstdDecompress,
  createGzip, createGunzip, createDeflate, createInflate, createDeflateRaw, createInflateRaw,
  createUnzip, createBrotliCompress, createBrotliDecompress,
  createZstdCompress, createZstdDecompress,
  gzip, gzipSync, gunzip, gunzipSync, deflate, deflateSync, inflate, inflateSync,
  deflateRaw, deflateRawSync, inflateRaw, inflateRawSync, unzip, unzipSync,
  brotliCompress, brotliCompressSync, brotliDecompress, brotliDecompressSync,
  zstdCompress, zstdCompressSync, zstdDecompress, zstdDecompressSync,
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
