// Node.js compatibility: the `buffer` module and the global `Buffer`.
(function () {
  'use strict';
  const core = __es.node_core;
  const E = core.errors;
  const V = core.validators;
  const ERR_INVALID_ARG_TYPE = E.ERR_INVALID_ARG_TYPE;
  const ERR_OUT_OF_RANGE = E.ERR_OUT_OF_RANGE;
  const ERR_INVALID_ARG_VALUE = E.ERR_INVALID_ARG_VALUE;
  const makeNodeError = E.makeNodeError;
  const validateNumber = V.validateNumber;

  const kMaxLength = 0x7fffffff;
  const kStringMaxLength = 0x1fffffe8;
  const MathFloor = Math.floor;
  const MathMin = Math.min;
  const MathTrunc = Math.trunc;
  const NumberIsInteger = Number.isInteger;
  const NumberIsNaN = Number.isNaN;
  const fromCharCode = String.fromCharCode;

  const U8 = Uint8Array;
  const U8Proto = U8.prototype;
  const TypedArrayProto = Object.getPrototypeOf(U8Proto);
  const getTypedArrayTag = Object.getOwnPropertyDescriptor(TypedArrayProto, Symbol.toStringTag).get;
  const u8IndexOf = U8Proto.indexOf;
  const u8LastIndexOf = U8Proto.lastIndexOf;
  const u8Fill = U8Proto.fill;
  const u8ToHex = typeof U8Proto.toHex === 'function' ? U8Proto.toHex : null;
  const u8ToBase64 = typeof U8Proto.toBase64 === 'function' ? U8Proto.toBase64 : null;
  const u8FromHex = typeof U8.fromHex === 'function' ? U8.fromHex : null;
  const u8FromBase64 = typeof U8.fromBase64 === 'function' ? U8.fromBase64 : null;
  const kB64Url = Object.freeze({ alphabet: 'base64url', omitPadding: true });
  const kB64DecodeStd = Object.freeze({ alphabet: 'base64', lastChunkHandling: 'loose' });
  const kB64DecodeUrl = Object.freeze({ alphabet: 'base64url', lastChunkHandling: 'loose' });
  const littleEndian = new U8(new Uint16Array([1]).buffer)[0] === 1;
  const SAB = typeof SharedArrayBuffer === 'function' ? SharedArrayBuffer : null;

  const nativeIsUint8Array = typeof __es.node_is_uint8_array === 'function' ? __es.node_is_uint8_array : null;
  const nativeIsTypedArray = typeof __es.node_is_typed_array === 'function' ? __es.node_is_typed_array : null;
  const nativeBufSubarray = typeof __es.node_buf_subarray === 'function' ? __es.node_buf_subarray : null;
  const nativeBufView = typeof __es.node_buf_view === 'function' ? __es.node_buf_view : null;
  const nativeBufIndexOf = typeof __es.node_buf_index_of === 'function' ? __es.node_buf_index_of : null;
  const nativeBufIsUtf8 = typeof __es.node_buf_is_utf8 === 'function' ? __es.node_buf_is_utf8 : null;
  const nativeBufIsAscii = typeof __es.node_buf_is_ascii === 'function' ? __es.node_buf_is_ascii : null;
  const nativeUtf8ByteLength = typeof __es.node_utf8_byte_length === 'function' ? __es.node_utf8_byte_length : null;
  const nativeBufUtf8Write = typeof __es.node_buf_utf8_write === 'function' ? __es.node_buf_utf8_write : null;
  const nativeBufUtf8Slice = typeof __es.node_buf_utf8_slice === 'function' ? __es.node_buf_utf8_slice : null;
  const nativeBufFromUtf8 = typeof __es.node_buf_from_utf8 === 'function' ? __es.node_buf_from_utf8 : null;

  const isUint8Array = nativeIsUint8Array !== null ? nativeIsUint8Array : function isUint8Array(value) {
    return getTypedArrayTag.call(value) === 'Uint8Array';
  };
  const isTypedArray = nativeIsTypedArray !== null ? nativeIsTypedArray : function isTypedArray(value) {
    return getTypedArrayTag.call(value) !== undefined;
  };
  function isAnyArrayBuffer(value) {
    return value instanceof ArrayBuffer || (SAB !== null && value instanceof SAB);
  }
  // A plain Uint8Array over part of `buf`, without species lookup.
  function view(buf, start, length) {
    if (nativeBufView !== null) {
      const v = nativeBufView(buf, start, length);
      if (v !== undefined) return v;
    }
    return new U8(buf.buffer, buf.byteOffset + start, length);
  }

  // Codecs are created on first use.
  let utf8Encoder = null, utf8Decoder = null, utf16Decoder = null;
  function encoder() { return utf8Encoder || (utf8Encoder = new TextEncoder()); }
  function decoder8() { return utf8Decoder || (utf8Decoder = new TextDecoder('utf-8', { ignoreBOM: true })); }
  function decoder16() { return utf16Decoder || (utf16Decoder = new TextDecoder('utf-16le', { ignoreBOM: true })); }

  function ERR_UNKNOWN_ENCODING(enc) {
    return makeNodeError(TypeError, 'ERR_UNKNOWN_ENCODING', 'Unknown encoding: ' + enc);
  }
  function ERR_BUFFER_OUT_OF_BOUNDS(name) {
    return makeNodeError(RangeError, 'ERR_BUFFER_OUT_OF_BOUNDS',
      name ? '"' + name + '" is outside of buffer bounds' : 'Attempt to access memory outside buffer bounds');
  }
  function ERR_INVALID_BUFFER_SIZE(suffix) {
    return makeNodeError(RangeError, 'ERR_INVALID_BUFFER_SIZE', 'Buffer size must be a multiple of ' + suffix);
  }

  // ---------------------------------------------------------------------------
  // FastBuffer is the real constructor; `Buffer` is the public function.
  class FastBuffer extends U8 {
    constructor(bufferOrLength, byteOffset, length) { super(bufferOrLength, byteOffset, length); }
  }
  const FastBufferProto = FastBuffer.prototype;

  function Buffer(arg, encodingOrOffset, length) {
    if (typeof arg === 'number') {
      if (typeof encodingOrOffset === 'string') throw ERR_INVALID_ARG_TYPE('string', 'string', arg);
      return Buffer.alloc(arg);
    }
    return Buffer.from(arg, encodingOrOffset, length);
  }
  Object.defineProperty(Buffer, Symbol.species, {
    enumerable: false, configurable: true, get() { return FastBuffer; },
  });
  FastBuffer.prototype.constructor = Buffer;
  Buffer.prototype = FastBuffer.prototype;
  Object.setPrototypeOf(Buffer, U8);
  // Informational only: allocations are not pooled. Node 24's value.
  Buffer.poolSize = 64 * 1024;

  // ---------------------------------------------------------------------------
  // Byte/string conversions.
  const hexTable = new Array(256);
  for (let i = 0; i < 256; i++) hexTable[i] = (i < 16 ? '0' : '') + i.toString(16);
  const hexValues = new Int8Array(128).fill(-1);
  for (let i = 0; i < 10; i++) hexValues[48 + i] = i;
  for (let i = 0; i < 6; i++) { hexValues[65 + i] = 10 + i; hexValues[97 + i] = 10 + i; }
  const b64Std = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
  const b64Url = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_';
  const b64Values = new Int8Array(128).fill(-1);
  for (let i = 0; i < 64; i++) b64Values[b64Std.charCodeAt(i)] = i;
  b64Values[45] = 62; // '-'
  b64Values[95] = 63; // '_'

  // Per-element JS costs far more than the native codecs, so long strings are measured
  // by encoding 4K-unit chunks into a fixed scratch buffer.
  let lengthScratch = null;
  function utf8Length(str) {
    if (nativeUtf8ByteLength !== null) return nativeUtf8ByteLength(str);
    const n = str.length;
    if (n < 256) return utf8LengthSmall(str);
    if (lengthScratch === null) lengthScratch = new U8(3 * 4097);
    const enc = encoder();
    let total = 0;
    for (let i = 0; i < n;) {
      let end = i + 4096;
      if (end >= n) {
        end = n;
      } else {
        const c = str.charCodeAt(end - 1);
        if (c >= 0xd800 && c <= 0xdbff) end++;
      }
      total += enc.encodeInto(i === 0 && end === n ? str : str.substring(i, end), lengthScratch).written;
      i = end;
    }
    return total;
  }

  function utf8LengthSmall(str) {
    const n = str.length;
    let len = n;
    for (let i = 0; i < n; i++) {
      const c = str.charCodeAt(i);
      if (c < 0x80) continue;
      if (c < 0x800) len += 1;
      else if (c >= 0xd800 && c <= 0xdbff && i + 1 < n && (str.charCodeAt(i + 1) & 0xfc00) === 0xdc00) { len += 2; i++; }
      else len += 2;
    }
    return len;
  }

  function base64ByteLength(str, bytes) {
    if (str.charCodeAt(bytes - 1) === 0x3d) bytes--;
    if (bytes > 1 && str.charCodeAt(bytes - 1) === 0x3d) bytes--;
    return (bytes * 3) >>> 2;
  }

  // Node's forgiving decoder: skips characters outside both alphabets, stops at '='.
  // Like Node's legacy decoder, it reads only each code unit's low byte, so
  // U+203D ('\u203d' & 0xff is '=') stops decoding and U+0141 decodes as 'A'.
  function base64DecodeInto(str, target, offset, max) {
    let acc = 0, bits = 0, written = 0;
    for (let i = 0, n = str.length; i < n; i++) {
      const c = str.charCodeAt(i) & 0xff;
      if (c === 0x3d) break;
      const v = c < 128 ? b64Values[c] : -1;
      if (v < 0) continue;
      acc = ((acc << 6) | v) & 0xffff;
      bits += 6;
      if (bits >= 8) {
        bits -= 8;
        if (written >= max) return written;
        target[offset + written++] = acc >>> bits;
      }
    }
    return written;
  }

  function hexDecodeInto(str, target, offset, max) {
    const n = MathMin(str.length >>> 1, max);
    for (let i = 0; i < n; i++) {
      const a = str.charCodeAt(2 * i), b = str.charCodeAt(2 * i + 1);
      const hi = a < 128 ? hexValues[a] : -1;
      const lo = b < 128 ? hexValues[b] : -1;
      if ((hi | lo) < 0) return i;
      target[offset + i] = (hi << 4) | lo;
    }
    return n;
  }

  function base64Encode(buf, start, end, table, pad) {
    let out = '';
    let i = start;
    for (; i + 2 < end; i += 3) {
      const n = (buf[i] << 16) | (buf[i + 1] << 8) | buf[i + 2];
      out += table[n >>> 18] + table[(n >>> 12) & 63] + table[(n >>> 6) & 63] + table[n & 63];
    }
    const rem = end - i;
    if (rem === 1) {
      const n = buf[i] << 16;
      out += table[n >>> 18] + table[(n >>> 12) & 63] + (pad ? '==' : '');
    } else if (rem === 2) {
      const n = (buf[i] << 16) | (buf[i + 1] << 8);
      out += table[n >>> 18] + table[(n >>> 12) & 63] + table[(n >>> 6) & 63] + (pad ? '=' : '');
    }
    return out;
  }

  function charCodesToString(units) {
    const n = units.length;
    if (n <= 0x2000) return fromCharCode.apply(null, units);
    let out = '';
    for (let i = 0; i < n; i += 0x2000) out += fromCharCode.apply(null, units.subarray(i, MathMin(i + 0x2000, n)));
    return out;
  }

  // ASCII bytes decode identically as UTF-8; the native decoder is much faster than any
  // widening. A short prefix probe avoids a wasted decode for binary data.
  function asciiPrefixEnd(buf, start, end) {
    const probeEnd = MathMin(end, start + 256);
    for (let i = start; i < probeEnd; i++) if (buf[i] > 0x7f) return i;
    return probeEnd;
  }
  function tryAsciiDecode(buf, start, end) {
    const n = end - start;
    const s = decoder8().decode(view(buf, start, n));
    // Valid multibyte sequences shrink the length; invalid bytes become U+FFFD.
    return s.length === n && s.indexOf('\ufffd') === -1 ? s : null;
  }

  function latin1Slice(buf, start, end) {
    const n = end - start;
    if (n <= 0) return '';
    if (n <= 16) {
      let s = '';
      for (let i = start; i < end; i++) s += fromCharCode(buf[i]);
      return s;
    }
    if (asciiPrefixEnd(buf, start, end) === MathMin(end, start + 256)) {
      const s = tryAsciiDecode(buf, start, end);
      if (s !== null) return s;
    }
    const wide = new Uint16Array(n);
    wide.set(view(buf, start, n));
    return littleEndian ? decoder16().decode(wide) : charCodesToString(wide);
  }

  function asciiSlice(buf, start, end) {
    const n = end - start;
    if (n <= 0) return '';
    if (n <= 16) {
      if (isAsciiRange(buf, start, end)) return latin1Slice(buf, start, end);
    } else if (asciiPrefixEnd(buf, start, end) === MathMin(end, start + 256)) {
      const s = tryAsciiDecode(buf, start, end);
      if (s !== null) return s;
    }
    const wide = new Uint16Array(n);
    for (let j = 0; j < n; j++) wide[j] = buf[start + j] & 0x7f;
    return littleEndian ? decoder16().decode(wide) : charCodesToString(wide);
  }

  function isAsciiRange(buf, start, end) {
    for (let i = start; i < end; i++) if (buf[i] > 0x7f) return false;
    return true;
  }

  function utf8Slice(buf, start, end) {
    if (end <= start) return '';
    if (nativeBufUtf8Slice !== null) {
      const s = nativeBufUtf8Slice(buf, start, end);
      if (s !== undefined) return s;
    }
    return decoder8().decode(view(buf, start, end - start));
  }

  function ucs2Slice(buf, start, end) {
    const n = (end - start) & ~1;
    if (n <= 0) return '';
    const bytes = view(buf, start, n);
    const s = decoder16().decode(bytes);
    // The decoder replaces lone surrogates; Node keeps them. Redo those rare strings by code unit.
    if (s.indexOf('�') === -1) return s;
    const units = new Uint16Array(n >>> 1);
    for (let i = 0, j = start; i < units.length; i++, j += 2) units[i] = buf[j] | (buf[j + 1] << 8);
    return charCodesToString(units);
  }

  function hexSlice(buf, start, end) {
    if (end <= start) return '';
    if (u8ToHex !== null) return u8ToHex.call(view(buf, start, end - start));
    let out = '';
    for (let i = start; i < end; i++) out += hexTable[buf[i]];
    return out;
  }

  function base64Slice(buf, start, end) {
    if (end <= start) return '';
    if (u8ToBase64 !== null) return u8ToBase64.call(view(buf, start, end - start));
    return base64Encode(buf, start, end, b64Std, true);
  }

  function base64urlSlice(buf, start, end) {
    if (end <= start) return '';
    if (u8ToBase64 !== null) return u8ToBase64.call(view(buf, start, end - start), kB64Url);
    return base64Encode(buf, start, end, b64Url, false);
  }

  function utf8Write(buf, str, offset, length) {
    if (length <= 0 || str.length === 0) return 0;
    if (nativeBufUtf8Write !== null) {
      const n = nativeBufUtf8Write(buf, str, offset, length);
      if (n >= 0) return n;
    }
    return encoder().encodeInto(str, view(buf, offset, length)).written;
  }

  function latin1Write(buf, str, offset, length) {
    const n = MathMin(str.length, length);
    if (n === 0) return 0;
    if (n >= 32) {
      // All-ASCII input is copied by the native encoder; anything else is rewritten below.
      const r = encoder().encodeInto(n === str.length ? str : str.substring(0, n), view(buf, offset, n));
      if (r.read === n && r.written === n) return n;
    }
    for (let i = 0; i < n; i++) buf[offset + i] = str.charCodeAt(i);
    return n;
  }

  function ucs2Write(buf, str, offset, length) {
    const units = MathMin(str.length, length >>> 1);
    if (littleEndian && ((buf.byteOffset + offset) & 1) === 0) {
      const wide = new Uint16Array(buf.buffer, buf.byteOffset + offset, units);
      for (let i = 0; i < units; i++) wide[i] = str.charCodeAt(i);
      return units * 2;
    }
    for (let i = 0, j = offset; i < units; i++, j += 2) {
      const c = str.charCodeAt(i);
      buf[j] = c;
      buf[j + 1] = c >>> 8;
    }
    return units * 2;
  }

  function hexWrite(buf, str, offset, length) {
    return hexDecodeInto(str, buf, offset, length);
  }

  function base64Write(buf, str, offset, length) {
    if (length <= 0) return 0;
    const decoded = fromBase64Fast(str, false);
    if (decoded !== null) {
      const n = MathMin(decoded.length, length);
      buf.set(n === decoded.length ? decoded : decoded.subarray(0, n), offset);
      return n;
    }
    return base64DecodeInto(str, buf, offset, length);
  }

  function base64urlWrite(buf, str, offset, length) {
    if (length <= 0) return 0;
    const decoded = fromBase64Fast(str, true);
    if (decoded !== null) {
      const n = MathMin(decoded.length, length);
      buf.set(n === decoded.length ? decoded : decoded.subarray(0, n), offset);
      return n;
    }
    return base64DecodeInto(str, buf, offset, length);
  }

  // Native strict decoders cover well-formed input; anything else takes Node's forgiving path.
  function fromBase64Fast(str, url) {
    if (u8FromBase64 === null) return null;
    try {
      return u8FromBase64(str, url ? kB64DecodeUrl : kB64DecodeStd);
    } catch {
      return null;
    }
  }

  function wrap(u8) {
    if (nativeBufSubarray !== null) {
      const b = nativeBufSubarray(u8, undefined, undefined, FastBufferProto);
      if (b !== undefined) return b;
    }
    return new FastBuffer(u8.buffer, u8.byteOffset, u8.length);
  }

  function fromUtf8(str) {
    if (nativeBufFromUtf8 !== null) return nativeBufFromUtf8(str, FastBufferProto);
    return wrap(encoder().encode(str));
  }
  function fromLatin1(str) {
    const buf = new FastBuffer(str.length);
    latin1Write(buf, str, 0, buf.length);
    return buf;
  }
  function fromUcs2(str) {
    const buf = new FastBuffer(str.length * 2);
    ucs2Write(buf, str, 0, buf.length);
    return buf;
  }
  function fromHex(str) {
    let s = str;
    if (s.length & 1) s = s.slice(0, -1);
    if (u8FromHex !== null) {
      try { return wrap(u8FromHex(s)); } catch { /* fall back to the forgiving path */ }
    }
    const buf = new FastBuffer(s.length >>> 1);
    const n = hexDecodeInto(s, buf, 0, buf.length);
    return n === buf.length ? buf : new FastBuffer(buf.buffer, 0, n);
  }
  function fromBase64Generic(str, url) {
    const decoded = fromBase64Fast(str, url);
    if (decoded !== null) return wrap(decoded);
    const buf = new FastBuffer(base64ByteLength(str, str.length));
    const n = base64DecodeInto(str, buf, 0, buf.length);
    return n === buf.length ? buf : new FastBuffer(buf.buffer, 0, n);
  }

  // Encoding operation tables.
  const encodingOps = {
    utf8: {
      encoding: 'utf8', encodingVal: 1,
      byteLength: utf8Length, write: utf8Write, slice: utf8Slice, fromString: fromUtf8,
    },
    ucs2: {
      encoding: 'utf16le', encodingVal: 3,
      byteLength: (s) => s.length * 2, write: ucs2Write, slice: ucs2Slice, fromString: fromUcs2,
    },
    latin1: {
      encoding: 'latin1', encodingVal: 4,
      byteLength: (s) => s.length, write: latin1Write, slice: latin1Slice, fromString: fromLatin1,
    },
    ascii: {
      encoding: 'ascii', encodingVal: 0,
      byteLength: (s) => s.length, write: latin1Write, slice: asciiSlice, fromString: fromLatin1,
    },
    base64: {
      encoding: 'base64', encodingVal: 2,
      byteLength: (s) => base64ByteLength(s, s.length), write: base64Write, slice: base64Slice,
      fromString: (s) => fromBase64Generic(s, false),
    },
    base64url: {
      encoding: 'base64url', encodingVal: 6,
      byteLength: (s) => base64ByteLength(s, s.length), write: base64urlWrite, slice: base64urlSlice,
      fromString: (s) => fromBase64Generic(s, true),
    },
    hex: {
      encoding: 'hex', encodingVal: 5,
      byteLength: (s) => s.length >>> 1, write: hexWrite, slice: hexSlice, fromString: fromHex,
    },
  };
  const encodingNames = Object.create(null);
  encodingNames.utf8 = encodingNames['utf-8'] = encodingOps.utf8;
  encodingNames.ucs2 = encodingNames['ucs-2'] = encodingNames.utf16le = encodingNames['utf-16le'] = encodingOps.ucs2;
  encodingNames.latin1 = encodingNames.binary = encodingOps.latin1;
  encodingNames.ascii = encodingOps.ascii;
  encodingNames.base64 = encodingOps.base64;
  encodingNames.base64url = encodingOps.base64url;
  encodingNames.hex = encodingOps.hex;

  function getEncodingOps(encoding) {
    encoding += '';
    const ops = encodingNames[encoding];
    if (ops !== undefined) return ops;
    return encodingNames[encoding.toLowerCase()];
  }

  function normalizeEncoding(enc) {
    if (enc == null || enc === 'utf8' || enc === 'utf-8') return 'utf8';
    if (enc === '') return 'utf8';
    const ops = getEncodingOps(enc);
    return ops === undefined ? undefined : ops.encoding;
  }

  // ---------------------------------------------------------------------------
  // Static methods.
  function fromString(string, encoding) {
    if (typeof encoding !== 'string' || encoding.length === 0 || encoding === 'utf8' || encoding === 'utf-8') {
      if (string.length === 0) return new FastBuffer();
      return fromUtf8(string);
    }
    const ops = getEncodingOps(encoding);
    if (ops === undefined) throw ERR_UNKNOWN_ENCODING(encoding);
    if (string.length === 0) return new FastBuffer();
    return ops.fromString(string);
  }

  function fromArrayBuffer(obj, byteOffset, length) {
    if (byteOffset === undefined) {
      byteOffset = 0;
    } else {
      byteOffset = +byteOffset;
      if (NumberIsNaN(byteOffset)) byteOffset = 0;
    }
    const maxLength = obj.byteLength - byteOffset;
    if (maxLength < 0) throw ERR_BUFFER_OUT_OF_BOUNDS('offset');
    if (length === undefined) {
      length = maxLength;
    } else {
      length = +length;
      if (length > 0) {
        if (length > maxLength) throw ERR_BUFFER_OUT_OF_BOUNDS('length');
      } else {
        length = 0;
      }
    }
    return new FastBuffer(obj, byteOffset, length);
  }

  function fromArrayLike(obj) {
    const len = obj.length;
    if (!(len > 0)) return new FastBuffer();
    const buf = new FastBuffer(MathFloor(len));
    buf.set(obj);
    return buf;
  }

  function fromObject(obj) {
    if (obj.length !== undefined || isAnyArrayBuffer(obj.buffer)) {
      if (typeof obj.length !== 'number') return new FastBuffer();
      return fromArrayLike(obj);
    }
    if (obj.type === 'Buffer' && Array.isArray(obj.data)) return fromArrayLike(obj.data);
  }

  Buffer.from = function from(value, encodingOrOffset, length) {
    if (typeof value === 'string') return fromString(value, encodingOrOffset);
    if (typeof value === 'object' && value !== null) {
      if (isAnyArrayBuffer(value)) return fromArrayBuffer(value, encodingOrOffset, length);
      const valueOf = value.valueOf && value.valueOf();
      if (valueOf != null && valueOf !== value && (typeof valueOf === 'string' || typeof valueOf === 'object')) {
        return from(valueOf, encodingOrOffset, length);
      }
      const b = fromObject(value);
      if (b) return b;
      if (typeof value[Symbol.toPrimitive] === 'function') {
        const primitive = value[Symbol.toPrimitive]('string');
        if (typeof primitive === 'string') return fromString(primitive, encodingOrOffset);
      }
      if (typeof value[Symbol.iterator] === 'function') return fromArrayLike(Array.from(value));
    }
    throw ERR_INVALID_ARG_TYPE('first argument', ['string', 'Buffer', 'ArrayBuffer', 'Array', 'Array-like Object'], value);
  };

  Buffer.copyBytesFrom = function copyBytesFrom(view, offset, length) {
    if (!isTypedArray(view)) throw ERR_INVALID_ARG_TYPE('view', ['TypedArray'], view);
    const viewLength = view.length;
    if (viewLength === 0) return new FastBuffer();
    let start = 0, end = viewLength;
    if (offset !== undefined || length !== undefined) {
      if (offset !== undefined) {
        V.validateInteger(offset, 'offset', 0);
        if (offset >= viewLength) return new FastBuffer();
        start = offset;
      }
      if (length !== undefined) {
        V.validateInteger(length, 'length', 0);
        end = MathMin(start + length, viewLength);
      }
    }
    const bpe = view.BYTES_PER_ELEMENT;
    const n = (end - start) * bpe;
    const buf = new FastBuffer(n);
    if (n > 0) buf.set(new U8(view.buffer, view.byteOffset + start * bpe, n));
    return buf;
  };

  Buffer.of = function of(...items) {
    const buf = new FastBuffer(items.length);
    for (let k = 0; k < items.length; k++) buf[k] = items[k];
    return buf;
  };

  function assertSize(size) {
    validateNumber(size, 'size', 0, kMaxLength);
  }

  Buffer.alloc = function alloc(size, fill, encoding) {
    assertSize(size);
    if (fill !== undefined && fill !== 0 && size > 0) {
      const buf = new FastBuffer(size);
      return _fill(buf, fill, 0, buf.length, encoding);
    }
    return new FastBuffer(size);
  };
  // Buffers are never pooled, so small allocations do not pin a shared slab.
  Buffer.allocUnsafe = function allocUnsafe(size) {
    assertSize(size);
    return new FastBuffer(size);
  };
  Buffer.allocUnsafeSlow = function allocUnsafeSlow(size) {
    assertSize(size);
    return new FastBuffer(size);
  };

  Buffer.isBuffer = function isBuffer(b) {
    return b instanceof Buffer;
  };

  function _compareRange(a, aStart, aEnd, b, bStart, bEnd) {
    const aLen = aEnd - aStart, bLen = bEnd - bStart;
    const n = MathMin(aLen, bLen);
    for (let i = 0; i < n; i++) {
      const x = a[aStart + i], y = b[bStart + i];
      if (x !== y) return x < y ? -1 : 1;
    }
    return aLen < bLen ? -1 : aLen > bLen ? 1 : 0;
  }

  Buffer.compare = function compare(buf1, buf2) {
    if (!isUint8Array(buf1)) throw ERR_INVALID_ARG_TYPE('buf1', ['Buffer', 'Uint8Array'], buf1);
    if (!isUint8Array(buf2)) throw ERR_INVALID_ARG_TYPE('buf2', ['Buffer', 'Uint8Array'], buf2);
    if (buf1 === buf2) return 0;
    return _compareRange(buf1, 0, buf1.length, buf2, 0, buf2.length);
  };

  Buffer.isEncoding = function isEncoding(encoding) {
    return typeof encoding === 'string' && encoding.length !== 0 && normalizeEncoding(encoding) !== undefined;
  };

  function validateOffset(value, name, min, max) {
    if (min === undefined) min = 0;
    if (max === undefined) max = kMaxLength;
    if (typeof value !== 'number') throw ERR_INVALID_ARG_TYPE(name, 'number', value);
    if (!NumberIsInteger(value)) throw ERR_OUT_OF_RANGE(name, 'an integer', value);
    if (value < min || value > max) throw ERR_OUT_OF_RANGE(name, '>= ' + min + ' && <= ' + max, value);
  }

  Buffer.concat = function concat(list, length) {
    V.validateArray(list, 'list');
    if (list.length === 0) return new FastBuffer();
    if (length === undefined) {
      length = 0;
      for (let i = 0; i < list.length; i++) {
        const l = list[i].length;
        if (l) length += l;
      }
    } else {
      validateOffset(length, 'length');
    }
    const buffer = new FastBuffer(length);
    let pos = 0;
    for (let i = 0; i < list.length; i++) {
      const buf = list[i];
      if (!isUint8Array(buf)) throw ERR_INVALID_ARG_TYPE('list[' + i + ']', ['Buffer', 'Uint8Array'], buf);
      pos += _copyActual(buf, buffer, pos, 0, buf.length);
    }
    // FastBuffer memory starts zeroed, so a short list needs no explicit fill.
    return buffer;
  };

  function byteLength(string, encoding) {
    if (typeof string !== 'string') {
      if (ArrayBuffer.isView(string) || isAnyArrayBuffer(string)) return string.byteLength;
      throw ERR_INVALID_ARG_TYPE('string', ['string', 'Buffer', 'ArrayBuffer'], string);
    }
    const len = string.length;
    if (len === 0) return 0;
    if (!encoding || encoding === 'utf8' || encoding === 'utf-8') return utf8Length(string);
    if (encoding === 'ascii' || encoding === 'latin1') return len;
    const ops = getEncodingOps(encoding);
    if (ops === undefined) return utf8Length(string);
    return ops.byteLength(string);
  }
  Buffer.byteLength = byteLength;

  // ---------------------------------------------------------------------------
  // Prototype: encoding-specific slices and writes (exposed like Node's).
  const proto = Buffer.prototype;

  function checkString(string) {
    if (typeof string !== 'string') throw makeNodeError(TypeError, 'ERR_INVALID_ARG_TYPE', 'argument must be a string');
  }
  function sliceArgs(buf, start, end, fn) {
    const len = buf.length;
    start = start === undefined ? 0 : MathTrunc(start) || 0;
    end = end === undefined ? len : MathTrunc(end) || 0;
    if (start < 0 || end > len || start > end) {
      if (start < 0 || start > len) throw ERR_OUT_OF_RANGE('start', '>= 0 && <= ' + len, start);
      if (end > len) throw ERR_OUT_OF_RANGE('end', '<= ' + len, end);
      return '';
    }
    return fn(buf, start, end);
  }
  function writeArgs(buf, string, offset, length, fn) {
    checkString(string);
    const len = buf.length;
    offset = offset === undefined ? 0 : MathTrunc(offset) || 0;
    if (offset < 0 || offset > len) throw ERR_BUFFER_OUT_OF_BOUNDS('offset');
    const remaining = len - offset;
    length = length === undefined ? remaining : MathTrunc(length) || 0;
    if (length < 0) throw ERR_BUFFER_OUT_OF_BOUNDS('length');
    if (length > remaining) length = remaining;
    return fn(buf, string, offset, length);
  }
  proto.asciiSlice = function asciiSliceMethod(start, end) { return sliceArgs(this, start, end, asciiSlice); };
  proto.base64Slice = function base64SliceMethod(start, end) { return sliceArgs(this, start, end, base64Slice); };
  proto.base64urlSlice = function base64urlSliceMethod(start, end) { return sliceArgs(this, start, end, base64urlSlice); };
  proto.latin1Slice = function latin1SliceMethod(start, end) { return sliceArgs(this, start, end, latin1Slice); };
  proto.hexSlice = function hexSliceMethod(start, end) { return sliceArgs(this, start, end, hexSlice); };
  proto.ucs2Slice = function ucs2SliceMethod(start, end) { return sliceArgs(this, start, end, ucs2Slice); };
  proto.utf8Slice = function utf8SliceMethod(start, end) { return sliceArgs(this, start, end, utf8Slice); };
  proto.asciiWrite = function asciiWriteMethod(string, offset, length) { return writeArgs(this, string, offset, length, latin1Write); };
  proto.base64Write = function base64WriteMethod(string, offset, length) { return writeArgs(this, string, offset, length, base64Write); };
  proto.base64urlWrite = function base64urlWriteMethod(string, offset, length) { return writeArgs(this, string, offset, length, base64urlWrite); };
  proto.latin1Write = function latin1WriteMethod(string, offset, length) { return writeArgs(this, string, offset, length, latin1Write); };
  proto.hexWrite = function hexWriteMethod(string, offset, length) { return writeArgs(this, string, offset, length, hexWrite); };
  proto.ucs2Write = function ucs2WriteMethod(string, offset, length) { return writeArgs(this, string, offset, length, ucs2Write); };
  proto.utf8Write = function utf8WriteMethod(string, offset, length) { return writeArgs(this, string, offset, length, utf8Write); };

  Object.defineProperty(proto, 'parent', {
    enumerable: true, configurable: true,
    get() { return this instanceof Buffer ? this.buffer : undefined; },
  });
  Object.defineProperty(proto, 'offset', {
    enumerable: true, configurable: true,
    get() { return this instanceof Buffer ? this.byteOffset : undefined; },
  });

  // ---------------------------------------------------------------------------
  // copy / toString / equals / compare.
  function toInteger(n, defaultVal) {
    n = +n;
    if (!NumberIsNaN(n) && n >= Number.MIN_SAFE_INTEGER && n <= Number.MAX_SAFE_INTEGER) {
      return n % 1 === 0 ? n : MathFloor(n);
    }
    return defaultVal;
  }

  function _copyActual(source, target, targetStart, sourceStart, sourceEnd) {
    if (sourceEnd - sourceStart > target.byteLength - targetStart) sourceEnd = sourceStart + target.byteLength - targetStart;
    let nb = sourceEnd - sourceStart;
    const sourceLen = source.byteLength - sourceStart;
    if (nb > sourceLen) nb = sourceLen;
    if (nb <= 0) return 0;
    if (sourceStart === 0 && nb === source.length) target.set(source, targetStart);
    else target.set(view(source, sourceStart, nb), targetStart);
    return nb;
  }

  function _copy(source, target, targetStart, sourceStart, sourceEnd) {
    if (!isUint8Array(source)) throw ERR_INVALID_ARG_TYPE('source', ['Buffer', 'Uint8Array'], source);
    if (!isUint8Array(target)) throw ERR_INVALID_ARG_TYPE('target', ['Buffer', 'Uint8Array'], target);
    if (targetStart === undefined) {
      targetStart = 0;
    } else {
      targetStart = NumberIsInteger(targetStart) ? targetStart : toInteger(targetStart, 0);
      if (targetStart < 0) throw ERR_OUT_OF_RANGE('targetStart', '>= 0', targetStart);
    }
    if (sourceStart === undefined) {
      sourceStart = 0;
    } else {
      sourceStart = NumberIsInteger(sourceStart) ? sourceStart : toInteger(sourceStart, 0);
      if (sourceStart < 0 || sourceStart > source.byteLength) {
        throw ERR_OUT_OF_RANGE('sourceStart', '>= 0 && <= ' + source.byteLength, sourceStart);
      }
    }
    if (sourceEnd === undefined) {
      sourceEnd = source.byteLength;
    } else {
      sourceEnd = NumberIsInteger(sourceEnd) ? sourceEnd : toInteger(sourceEnd, 0);
      if (sourceEnd < 0) throw ERR_OUT_OF_RANGE('sourceEnd', '>= 0', sourceEnd);
    }
    if (targetStart >= target.byteLength || sourceStart >= sourceEnd) return 0;
    return _copyActual(source, target, targetStart, sourceStart, sourceEnd);
  }

  proto.copy = function copy(target, targetStart, sourceStart, sourceEnd) {
    return _copy(this, target, targetStart, sourceStart, sourceEnd);
  };

  proto.toString = function toString(encoding, start, end) {
    if (arguments.length === 0) return utf8Slice(this, 0, this.length);
    const len = this.length;
    if (start <= 0) start = 0;
    else if (start >= len) return '';
    else start = MathTrunc(start) || 0;
    if (end === undefined || end > len) end = len;
    else end = MathTrunc(end) || 0;
    if (end <= start) return '';
    if (encoding === undefined || encoding === 'utf8' || encoding === 'utf-8') return utf8Slice(this, start, end);
    const ops = getEncodingOps(encoding);
    if (ops === undefined) throw ERR_UNKNOWN_ENCODING(encoding);
    return ops.slice(this, start, end);
  };
  proto.toLocaleString = proto.toString;

  proto.equals = function equals(otherBuffer) {
    if (!isUint8Array(otherBuffer)) throw ERR_INVALID_ARG_TYPE('otherBuffer', ['Buffer', 'Uint8Array'], otherBuffer);
    if (this === otherBuffer) return true;
    const len = this.byteLength;
    if (len !== otherBuffer.byteLength) return false;
    return len === 0 || _compareRange(this, 0, len, otherBuffer, 0, len) === 0;
  };

  proto.compare = function compare(target, targetStart, targetEnd, sourceStart, sourceEnd) {
    if (!isUint8Array(target)) throw ERR_INVALID_ARG_TYPE('target', ['Buffer', 'Uint8Array'], target);
    if (arguments.length === 1) return _compareRange(this, 0, this.length, target, 0, target.length);
    if (targetStart === undefined) targetStart = 0;
    else validateOffset(targetStart, 'targetStart');
    if (targetEnd === undefined) targetEnd = target.length;
    else validateOffset(targetEnd, 'targetEnd', 0, target.length);
    if (sourceStart === undefined) sourceStart = 0;
    else validateOffset(sourceStart, 'sourceStart');
    if (sourceEnd === undefined) sourceEnd = this.length;
    else validateOffset(sourceEnd, 'sourceEnd', 0, this.length);
    if (sourceStart >= sourceEnd) return targetStart >= targetEnd ? 0 : -1;
    if (targetStart >= targetEnd) return 1;
    if (sourceStart > this.length) throw ERR_OUT_OF_RANGE('sourceStart', '<= ' + this.length, sourceStart);
    if (targetStart > target.length) throw ERR_OUT_OF_RANGE('targetStart', '<= ' + target.length, targetStart);
    return _compareRange(this, sourceStart, sourceEnd, target, targetStart, targetEnd);
  };

  // ---------------------------------------------------------------------------
  // indexOf / lastIndexOf / includes.
  function indexOfOffset(length, offset, needleLength, forward) {
    if (offset < 0) {
      if (offset + length >= 0) return length + offset;
      if (forward || needleLength === 0) return 0;
      return -1;
    }
    if (offset + needleLength <= length) return offset;
    if (needleLength === 0) return length;
    if (forward) return -1;
    return length - 1;
  }

  function matchAt(hay, needle, pos, nlen) {
    for (let j = 1; j < nlen; j++) if (hay[pos + j] !== needle[j]) return false;
    return true;
  }

  // Byte search; `even` restricts matches to 16-bit unit boundaries (UTF-16LE).
  function searchBytes(hay, needle, nlen, start, forward, even) {
    if (nativeBufIndexOf !== null) {
      const idx = nativeBufIndexOf(hay, needle, start, (forward ? 1 : 0) | (even ? 2 : 0));
      if (idx !== -2) return idx;
    }
    const hlen = hay.length;
    const first = needle[0];
    const last = hlen - nlen;
    if (forward) {
      let i = start;
      while (i <= last) {
        i = u8IndexOf.call(hay, first, i);
        if (i === -1 || i > last) return -1;
        if ((!even || (i & 1) === 0) && matchAt(hay, needle, i, nlen)) return i;
        i++;
      }
      return -1;
    }
    let i = MathMin(start, last);
    while (i >= 0) {
      i = u8LastIndexOf.call(hay, first, i);
      if (i === -1) return -1;
      if ((!even || (i & 1) === 0) && matchAt(hay, needle, i, nlen)) return i;
      i--;
    }
    return -1;
  }

  function indexOfBytes(buffer, needle, byteOffset, ucs2, forward) {
    const hlen = buffer.length;
    let nlen = needle.length;
    const opt = indexOfOffset(hlen, byteOffset, nlen, forward);
    if (nlen === 0) return opt;
    if (hlen === 0 || opt <= -1) return -1;
    if ((forward && nlen + opt > hlen) || nlen > hlen) return -1;
    if (ucs2) {
      if (hlen < 2 || nlen < 2) return -1;
      nlen &= ~1;
      return searchBytes(buffer, needle, nlen, opt & ~1, forward, true);
    }
    return searchBytes(buffer, needle, nlen, opt, forward, false);
  }

  function bidirectionalIndexOf(buffer, val, byteOffset, encoding, dir) {
    if (!isUint8Array(buffer)) throw ERR_INVALID_ARG_TYPE('buffer', ['Buffer', 'Uint8Array'], buffer);
    if (typeof byteOffset === 'string') {
      encoding = byteOffset;
      byteOffset = undefined;
    } else if (byteOffset > 0x7fffffff) {
      byteOffset = 0x7fffffff;
    } else if (byteOffset < -0x80000000) {
      byteOffset = -0x80000000;
    }
    byteOffset = +byteOffset;
    if (NumberIsNaN(byteOffset)) byteOffset = dir ? 0 : (buffer.length || buffer.byteLength);
    byteOffset = MathTrunc(byteOffset);

    if (typeof val === 'number') {
      const len = buffer.length;
      const opt = indexOfOffset(len, byteOffset, 1, dir);
      if (opt <= -1 || len === 0) return -1;
      const b = (val >>> 0) & 0xff;
      if (nativeBufIndexOf !== null) {
        const idx = nativeBufIndexOf(buffer, undefined, opt, (b << 2) | (dir ? 1 : 0));
        if (idx !== -2) return idx;
      }
      return dir ? u8IndexOf.call(buffer, b, opt) : u8LastIndexOf.call(buffer, b, opt);
    }

    const ops = encoding === undefined ? encodingOps.utf8 : getEncodingOps(encoding);
    if (typeof val === 'string') {
      if (ops === undefined) throw ERR_UNKNOWN_ENCODING(encoding);
      const vlen = val.length;
      if (vlen === 0) return indexOfOffset(buffer.length, byteOffset, 0, dir);
      if (nativeBufIndexOf !== null && (ops === encodingOps.utf8 || ops === encodingOps.latin1 || ops === encodingOps.ascii)) {
        const hlen = buffer.length;
        const opt = indexOfOffset(hlen, byteOffset, vlen, dir);
        if (hlen === 0 || opt <= -1 || (dir && vlen + opt > hlen) || vlen > hlen) return -1;
        const idx = nativeBufIndexOf(buffer, val, opt, dir ? 1 : 0);
        if (idx !== -2) return idx;
      }
      const needle = ops.fromString(val);
      return indexOfBytes(buffer, needle, byteOffset, ops === encodingOps.ucs2, dir);
    }
    if (isUint8Array(val)) {
      return indexOfBytes(buffer, val, byteOffset, ops === encodingOps.ucs2, dir);
    }
    throw ERR_INVALID_ARG_TYPE('value', ['number', 'string', 'Buffer', 'Uint8Array'], val);
  }

  proto.indexOf = function indexOf(val, byteOffset, encoding) {
    return bidirectionalIndexOf(this, val, byteOffset, encoding, true);
  };
  proto.lastIndexOf = function lastIndexOf(val, byteOffset, encoding) {
    return bidirectionalIndexOf(this, val, byteOffset, encoding, false);
  };
  proto.includes = function includes(val, byteOffset, encoding) {
    return this.indexOf(val, byteOffset, encoding) !== -1;
  };

  // ---------------------------------------------------------------------------
  // fill.
  function fillPattern(buf, pattern, offset, end) {
    const n = end - offset;
    const plen = pattern.length;
    if (pattern.buffer === buf.buffer) pattern = new U8(pattern);
    const first = MathMin(plen, n);
    buf.set(first === plen ? pattern : new U8(pattern.buffer, pattern.byteOffset, first), offset);
    let filled = first;
    while (filled < n) {
      const chunk = MathMin(filled, n - filled);
      buf.copyWithin(offset + filled, offset, offset + chunk);
      filled += chunk;
    }
  }

  function _fill(buf, value, offset, end, encoding) {
    let ops;
    if (typeof value === 'string') {
      if (offset === undefined || typeof offset === 'string') {
        encoding = offset;
        offset = 0;
        end = buf.length;
      } else if (typeof end === 'string') {
        encoding = end;
        end = buf.length;
      }
      ops = encoding === undefined || encoding === null || encoding === '' ? encodingOps.utf8 : getEncodingOps(encoding);
      if (ops === undefined) {
        V.validateString(encoding, 'encoding');
        throw ERR_UNKNOWN_ENCODING(encoding);
      }
      if (value.length === 0) {
        value = 0;
      } else if (value.length === 1) {
        if (ops === encodingOps.utf8) {
          const code = value.charCodeAt(0);
          if (code < 128) value = code;
        } else if (ops === encodingOps.latin1) {
          value = value.charCodeAt(0);
        }
      }
    }

    if (offset === undefined) {
      offset = 0;
      end = buf.length;
    } else {
      validateOffset(offset, 'offset');
      if (end === undefined) end = buf.length;
      else validateOffset(end, 'end', 0, buf.length);
      if (offset >= end) return buf;
    }
    if (offset > end || end > buf.byteLength) throw ERR_BUFFER_OUT_OF_BOUNDS();

    if (typeof value === 'number') {
      u8Fill.call(buf, value, offset, end);
    } else if (typeof value === 'string') {
      const bytes = ops.fromString(value);
      if (bytes.length === 0) throw ERR_INVALID_ARG_VALUE('value', value);
      fillPattern(buf, bytes, offset, end);
    } else if (ArrayBuffer.isView(value)) {
      const bytes = isUint8Array(value) ? value : new U8(value.buffer, value.byteOffset, value.byteLength);
      if (bytes.length === 0) throw ERR_INVALID_ARG_VALUE('value', value);
      fillPattern(buf, bytes, offset, end);
    } else {
      u8Fill.call(buf, (value >>> 0) & 255, offset, end);
    }
    return buf;
  }

  proto.fill = function fill(value, offset, end, encoding) {
    return _fill(this, value, offset, end, encoding);
  };

  // ---------------------------------------------------------------------------
  // write / toJSON / slice / swap.
  proto.write = function write(string, offset, length, encoding) {
    if (offset === undefined) {
      checkString(string);
      return utf8Write(this, string, 0, this.length);
    }
    if (length === undefined && typeof offset === 'string') {
      encoding = offset;
      length = this.length;
      offset = 0;
    } else {
      validateOffset(offset, 'offset', 0, this.length);
      const remaining = this.length - offset;
      if (length === undefined) {
        length = remaining;
      } else if (typeof length === 'string') {
        encoding = length;
        length = remaining;
      } else {
        validateOffset(length, 'length', 0, this.length);
        if (length > remaining) length = remaining;
      }
    }
    checkString(string);
    if (!encoding || encoding === 'utf8' || encoding === 'utf-8') return utf8Write(this, string, offset, length);
    const ops = getEncodingOps(encoding);
    if (ops === undefined) throw ERR_UNKNOWN_ENCODING(encoding);
    return ops.write(this, string, offset, length);
  };

  proto.toJSON = function toJSON() {
    const n = this.length;
    const data = new Array(n);
    for (let i = 0; i < n; ++i) data[i] = this[i];
    return { type: 'Buffer', data };
  };

  function adjustOffset(offset, length) {
    offset = MathTrunc(offset);
    if (offset === 0 || NumberIsNaN(offset)) return 0;
    if (offset < 0) {
      offset += length;
      return offset > 0 ? offset : 0;
    }
    if (offset < length) return offset;
    return length;
  }

  proto.subarray = function subarray(start, end) {
    if (nativeBufSubarray !== null) {
      const out = nativeBufSubarray(this, start, end, FastBufferProto);
      if (out !== undefined) return out;
    }
    const srcLength = this.length;
    start = adjustOffset(start, srcLength);
    end = end !== undefined ? adjustOffset(end, srcLength) : srcLength;
    const newLength = end > start ? end - start : 0;
    return new FastBuffer(this.buffer, this.byteOffset + start, newLength);
  };
  proto.slice = function slice(start, end) {
    return this.subarray(start, end);
  };

  proto.swap16 = function swap16() {
    const len = this.length;
    if (len % 2 !== 0) throw ERR_INVALID_BUFFER_SIZE('16-bits');
    for (let i = 0; i < len; i += 2) {
      const t = this[i]; this[i] = this[i + 1]; this[i + 1] = t;
    }
    return this;
  };
  proto.swap32 = function swap32() {
    const len = this.length;
    if (len % 4 !== 0) throw ERR_INVALID_BUFFER_SIZE('32-bits');
    for (let i = 0; i < len; i += 4) {
      let t = this[i]; this[i] = this[i + 3]; this[i + 3] = t;
      t = this[i + 1]; this[i + 1] = this[i + 2]; this[i + 2] = t;
    }
    return this;
  };
  proto.swap64 = function swap64() {
    const len = this.length;
    if (len % 8 !== 0) throw ERR_INVALID_BUFFER_SIZE('64-bits');
    for (let i = 0; i < len; i += 8) {
      for (let a = i, b = i + 7; a < b; a++, b--) {
        const t = this[a]; this[a] = this[b]; this[b] = t;
      }
    }
    return this;
  };

  let INSPECT_MAX_BYTES = 50;
  const customInspect = Symbol.for('nodejs.util.inspect.custom');
  proto[customInspect] = function inspect() {
    const max = INSPECT_MAX_BYTES;
    const actualMax = MathMin(max, this.length);
    const remaining = this.length - max;
    let str = '';
    for (let i = 0; i < actualMax; i++) str += (i === 0 ? '' : ' ') + hexTable[this[i]];
    if (remaining > 0) str += ' ... ' + remaining + ' more byte' + (remaining > 1 ? 's' : '');
    let name = 'Buffer';
    try { if (this.constructor && this.constructor.name) name = this.constructor.name; } catch { /* keep default */ }
    return '<' + name + ' ' + str + '>';
  };
  proto.inspect = proto[customInspect];

  // ---------------------------------------------------------------------------
  // Numeric reads and writes (Node's lib/internal/buffer.js semantics).
  const float32Array = new Float32Array(1);
  const uInt8Float32Array = new U8(float32Array.buffer);
  const float64Array = new Float64Array(1);
  const uInt8Float64Array = new U8(float64Array.buffer);

  function checkBounds(buf, offset, byteLength) {
    validateNumber(offset, 'offset');
    if (buf[offset] === undefined || buf[offset + byteLength] === undefined) {
      boundsError(offset, buf.length - (byteLength + 1));
    }
  }

  function checkInt(value, min, max, buf, offset, byteLength) {
    if (value > max || value < min) {
      const n = typeof min === 'bigint' ? 'n' : '';
      let range;
      if (byteLength > 3) {
        if (min === 0 || min === 0n) {
          range = '>= 0' + n + ' and < 2' + n + ' ** ' + ((byteLength + 1) * 8) + n;
        } else {
          range = '>= -(2' + n + ' ** ' + ((byteLength + 1) * 8 - 1) + n + ') and < 2' + n + ' ** ' +
            ((byteLength + 1) * 8 - 1) + n;
        }
      } else {
        range = '>= ' + min + n + ' and <= ' + max + n;
      }
      throw ERR_OUT_OF_RANGE('value', range, value);
    }
    checkBounds(buf, offset, byteLength);
  }

  function boundsError(value, length, type) {
    if (MathFloor(value) !== value) {
      validateNumber(value, type);
      throw ERR_OUT_OF_RANGE(type || 'offset', 'an integer', value);
    }
    if (length < 0) throw ERR_BUFFER_OUT_OF_BOUNDS();
    throw ERR_OUT_OF_RANGE(type || 'offset', '>= ' + (type ? 1 : 0) + ' and <= ' + length, value);
  }

  function readCheck(buf, offset, n) {
    validateNumber(offset, 'offset');
    if (buf[offset] === undefined || buf[offset + n - 1] === undefined) boundsError(offset, buf.length - n);
  }

  // Generic unsigned reads for 1..6 bytes after bounds checks.
  function rawUIntLE(buf, offset, n) {
    let val = 0, mul = 1;
    for (let i = 0; i < n; i++) { val += buf[offset + i] * mul; mul *= 0x100; }
    return val;
  }
  function rawUIntBE(buf, offset, n) {
    let val = 0;
    for (let i = 0; i < n; i++) val = val * 0x100 + buf[offset + i];
    return val;
  }

  function readUInt8(offset = 0) {
    validateNumber(offset, 'offset');
    const val = this[offset];
    if (val === undefined) boundsError(offset, this.length - 1);
    return val;
  }
  function readInt8(offset = 0) {
    validateNumber(offset, 'offset');
    const val = this[offset];
    if (val === undefined) boundsError(offset, this.length - 1);
    return val | (val & 2 ** 7) * 0x1fffffe;
  }
  function readUInt16LE(offset = 0) {
    validateNumber(offset, 'offset');
    const first = this[offset], last = this[offset + 1];
    if (first === undefined || last === undefined) boundsError(offset, this.length - 2);
    return first + last * 2 ** 8;
  }
  function readUInt16BE(offset = 0) {
    validateNumber(offset, 'offset');
    const first = this[offset], last = this[offset + 1];
    if (first === undefined || last === undefined) boundsError(offset, this.length - 2);
    return first * 2 ** 8 + last;
  }
  function readInt16LE(offset = 0) {
    validateNumber(offset, 'offset');
    const first = this[offset], last = this[offset + 1];
    if (first === undefined || last === undefined) boundsError(offset, this.length - 2);
    const val = first + last * 2 ** 8;
    return val | (val & 2 ** 15) * 0x1fffe;
  }
  function readInt16BE(offset = 0) {
    validateNumber(offset, 'offset');
    const first = this[offset], last = this[offset + 1];
    if (first === undefined || last === undefined) boundsError(offset, this.length - 2);
    const val = first * 2 ** 8 + last;
    return val | (val & 2 ** 15) * 0x1fffe;
  }
  function readUInt32LE(offset = 0) {
    validateNumber(offset, 'offset');
    const first = this[offset], last = this[offset + 3];
    if (first === undefined || last === undefined) boundsError(offset, this.length - 4);
    return first + this[offset + 1] * 2 ** 8 + this[offset + 2] * 2 ** 16 + last * 2 ** 24;
  }
  function readUInt32BE(offset = 0) {
    validateNumber(offset, 'offset');
    const first = this[offset], last = this[offset + 3];
    if (first === undefined || last === undefined) boundsError(offset, this.length - 4);
    return first * 2 ** 24 + this[offset + 1] * 2 ** 16 + this[offset + 2] * 2 ** 8 + last;
  }
  function readInt32LE(offset = 0) {
    validateNumber(offset, 'offset');
    const first = this[offset], last = this[offset + 3];
    if (first === undefined || last === undefined) boundsError(offset, this.length - 4);
    return first + this[offset + 1] * 2 ** 8 + this[offset + 2] * 2 ** 16 + (last << 24);
  }
  function readInt32BE(offset = 0) {
    validateNumber(offset, 'offset');
    const first = this[offset], last = this[offset + 3];
    if (first === undefined || last === undefined) boundsError(offset, this.length - 4);
    return (first << 24) + this[offset + 1] * 2 ** 16 + this[offset + 2] * 2 ** 8 + last;
  }

  function readUIntLE(offset, byteLength) {
    if (offset === undefined) throw ERR_INVALID_ARG_TYPE('offset', 'number', offset);
    if (byteLength === 4) return this.readUInt32LE(offset);
    if (byteLength === 2) return this.readUInt16LE(offset);
    if (byteLength === 1) return this.readUInt8(offset);
    if (byteLength === 3 || byteLength === 5 || byteLength === 6) {
      readCheck(this, offset, byteLength);
      return rawUIntLE(this, offset, byteLength);
    }
    boundsError(byteLength, 6, 'byteLength');
  }
  function readUIntBE(offset, byteLength) {
    if (offset === undefined) throw ERR_INVALID_ARG_TYPE('offset', 'number', offset);
    if (byteLength === 4) return this.readUInt32BE(offset);
    if (byteLength === 2) return this.readUInt16BE(offset);
    if (byteLength === 1) return this.readUInt8(offset);
    if (byteLength === 3 || byteLength === 5 || byteLength === 6) {
      readCheck(this, offset, byteLength);
      return rawUIntBE(this, offset, byteLength);
    }
    boundsError(byteLength, 6, 'byteLength');
  }
  function signExtend(val, byteLength) {
    const limit = 2 ** (byteLength * 8 - 1);
    return val >= limit ? val - limit * 2 : val;
  }
  function readIntLE(offset, byteLength) {
    if (offset === undefined) throw ERR_INVALID_ARG_TYPE('offset', 'number', offset);
    if (byteLength === 4) return this.readInt32LE(offset);
    if (byteLength === 2) return this.readInt16LE(offset);
    if (byteLength === 1) return this.readInt8(offset);
    if (byteLength === 3 || byteLength === 5 || byteLength === 6) {
      readCheck(this, offset, byteLength);
      return signExtend(rawUIntLE(this, offset, byteLength), byteLength);
    }
    boundsError(byteLength, 6, 'byteLength');
  }
  function readIntBE(offset, byteLength) {
    if (offset === undefined) throw ERR_INVALID_ARG_TYPE('offset', 'number', offset);
    if (byteLength === 4) return this.readInt32BE(offset);
    if (byteLength === 2) return this.readInt16BE(offset);
    if (byteLength === 1) return this.readInt8(offset);
    if (byteLength === 3 || byteLength === 5 || byteLength === 6) {
      readCheck(this, offset, byteLength);
      return signExtend(rawUIntBE(this, offset, byteLength), byteLength);
    }
    boundsError(byteLength, 6, 'byteLength');
  }

  function readBigUInt64LE(offset = 0) {
    readCheck(this, offset, 8);
    const lo = this[offset] + this[offset + 1] * 2 ** 8 + this[offset + 2] * 2 ** 16 + this[offset + 3] * 2 ** 24;
    const hi = this[offset + 4] + this[offset + 5] * 2 ** 8 + this[offset + 6] * 2 ** 16 + this[offset + 7] * 2 ** 24;
    return BigInt(lo) + (BigInt(hi) << 32n);
  }
  function readBigUInt64BE(offset = 0) {
    readCheck(this, offset, 8);
    const hi = this[offset] * 2 ** 24 + this[offset + 1] * 2 ** 16 + this[offset + 2] * 2 ** 8 + this[offset + 3];
    const lo = this[offset + 4] * 2 ** 24 + this[offset + 5] * 2 ** 16 + this[offset + 6] * 2 ** 8 + this[offset + 7];
    return (BigInt(hi) << 32n) + BigInt(lo);
  }
  function readBigInt64LE(offset = 0) {
    readCheck(this, offset, 8);
    const val = this[offset + 4] + this[offset + 5] * 2 ** 8 + this[offset + 6] * 2 ** 16 + (this[offset + 7] << 24);
    return (BigInt(val) << 32n) +
      BigInt(this[offset] + this[offset + 1] * 2 ** 8 + this[offset + 2] * 2 ** 16 + this[offset + 3] * 2 ** 24);
  }
  function readBigInt64BE(offset = 0) {
    readCheck(this, offset, 8);
    const val = (this[offset] << 24) + this[offset + 1] * 2 ** 16 + this[offset + 2] * 2 ** 8 + this[offset + 3];
    return (BigInt(val) << 32n) +
      BigInt(this[offset + 4] * 2 ** 24 + this[offset + 5] * 2 ** 16 + this[offset + 6] * 2 ** 8 + this[offset + 7]);
  }

  function readFloatForwards(offset = 0) {
    readCheck(this, offset, 4);
    uInt8Float32Array[0] = this[offset];
    uInt8Float32Array[1] = this[offset + 1];
    uInt8Float32Array[2] = this[offset + 2];
    uInt8Float32Array[3] = this[offset + 3];
    return float32Array[0];
  }
  function readFloatBackwards(offset = 0) {
    readCheck(this, offset, 4);
    uInt8Float32Array[3] = this[offset];
    uInt8Float32Array[2] = this[offset + 1];
    uInt8Float32Array[1] = this[offset + 2];
    uInt8Float32Array[0] = this[offset + 3];
    return float32Array[0];
  }
  function readDoubleForwards(offset = 0) {
    readCheck(this, offset, 8);
    for (let i = 0; i < 8; i++) uInt8Float64Array[i] = this[offset + i];
    return float64Array[0];
  }
  function readDoubleBackwards(offset = 0) {
    readCheck(this, offset, 8);
    for (let i = 0; i < 8; i++) uInt8Float64Array[7 - i] = this[offset + i];
    return float64Array[0];
  }

  // Writes.
  function writeU_Int8(buf, value, offset, min, max) {
    value = +value;
    validateNumber(offset, 'offset');
    if (value > max || value < min) throw ERR_OUT_OF_RANGE('value', '>= ' + min + ' and <= ' + max, value);
    if (buf[offset] === undefined) boundsError(offset, buf.length - 1);
    buf[offset] = value;
    return offset + 1;
  }
  function writeLE(buf, value, offset, n, min, max) {
    value = +value;
    checkInt(value, min, max, buf, offset, n - 1);
    if (n <= 4) {
      for (let i = 0; i < n; i++) buf[offset + i] = value >>> (8 * i);
    } else {
      const hi = MathFloor(value * 2 ** -32);
      buf[offset] = value;
      buf[offset + 1] = value >>> 8;
      buf[offset + 2] = value >>> 16;
      buf[offset + 3] = value >>> 24;
      buf[offset + 4] = hi;
      if (n === 6) buf[offset + 5] = hi >>> 8;
    }
    return offset + n;
  }
  function writeBE(buf, value, offset, n, min, max) {
    value = +value;
    checkInt(value, min, max, buf, offset, n - 1);
    if (n <= 4) {
      for (let i = 0; i < n; i++) buf[offset + n - 1 - i] = value >>> (8 * i);
    } else {
      const hi = MathFloor(value * 2 ** -32);
      const end = offset + n - 1;
      buf[end] = value;
      buf[end - 1] = value >>> 8;
      buf[end - 2] = value >>> 16;
      buf[end - 3] = value >>> 24;
      buf[end - 4] = hi;
      if (n === 6) buf[end - 5] = hi >>> 8;
    }
    return offset + n;
  }

  function writeUInt8(value, offset = 0) { return writeU_Int8(this, value, offset, 0, 0xff); }
  function writeInt8(value, offset = 0) { return writeU_Int8(this, value, offset, -0x80, 0x7f); }
  function writeUInt16LE(value, offset = 0) { return writeLE(this, value, offset, 2, 0, 0xffff); }
  function writeUInt16BE(value, offset = 0) { return writeBE(this, value, offset, 2, 0, 0xffff); }
  function writeInt16LE(value, offset = 0) { return writeLE(this, value, offset, 2, -0x8000, 0x7fff); }
  function writeInt16BE(value, offset = 0) { return writeBE(this, value, offset, 2, -0x8000, 0x7fff); }
  function writeUInt32LE(value, offset = 0) { return writeLE(this, value, offset, 4, 0, 0xffffffff); }
  function writeUInt32BE(value, offset = 0) { return writeBE(this, value, offset, 4, 0, 0xffffffff); }
  function writeInt32LE(value, offset = 0) { return writeLE(this, value, offset, 4, -0x80000000, 0x7fffffff); }
  function writeInt32BE(value, offset = 0) { return writeBE(this, value, offset, 4, -0x80000000, 0x7fffffff); }

  const uintMax = [0, 0xff, 0xffff, 0xffffff, 0xffffffff, 0xffffffffff, 0xffffffffffff];
  const intMax = [0, 0x7f, 0x7fff, 0x7fffff, 0x7fffffff, 0x7fffffffff, 0x7fffffffffff];
  function validByteLength(byteLength) {
    return byteLength === 1 || byteLength === 2 || byteLength === 3 || byteLength === 4 ||
      byteLength === 5 || byteLength === 6;
  }
  function writeUIntLE(value, offset, byteLength) {
    if (!validByteLength(byteLength)) boundsError(byteLength, 6, 'byteLength');
    if (byteLength === 1) return writeU_Int8(this, value, offset, 0, 0xff);
    return writeLE(this, value, offset, byteLength, 0, uintMax[byteLength]);
  }
  function writeUIntBE(value, offset, byteLength) {
    if (!validByteLength(byteLength)) boundsError(byteLength, 6, 'byteLength');
    if (byteLength === 1) return writeU_Int8(this, value, offset, 0, 0xff);
    return writeBE(this, value, offset, byteLength, 0, uintMax[byteLength]);
  }
  function writeIntLE(value, offset, byteLength) {
    if (!validByteLength(byteLength)) boundsError(byteLength, 6, 'byteLength');
    if (byteLength === 1) return writeU_Int8(this, value, offset, -0x80, 0x7f);
    return writeLE(this, value, offset, byteLength, -intMax[byteLength] - 1, intMax[byteLength]);
  }
  function writeIntBE(value, offset, byteLength) {
    if (!validByteLength(byteLength)) boundsError(byteLength, 6, 'byteLength');
    if (byteLength === 1) return writeU_Int8(this, value, offset, -0x80, 0x7f);
    return writeBE(this, value, offset, byteLength, -intMax[byteLength] - 1, intMax[byteLength]);
  }

  function writeBigU_Int64LE(buf, value, offset, min, max) {
    checkInt(value, min, max, buf, offset, 7);
    let lo = Number(value & 0xffffffffn);
    buf[offset++] = lo; lo = lo >> 8;
    buf[offset++] = lo; lo = lo >> 8;
    buf[offset++] = lo; lo = lo >> 8;
    buf[offset++] = lo;
    let hi = Number((value >> 32n) & 0xffffffffn);
    buf[offset++] = hi; hi = hi >> 8;
    buf[offset++] = hi; hi = hi >> 8;
    buf[offset++] = hi; hi = hi >> 8;
    buf[offset++] = hi;
    return offset;
  }
  function writeBigU_Int64BE(buf, value, offset, min, max) {
    checkInt(value, min, max, buf, offset, 7);
    let lo = Number(value & 0xffffffffn);
    buf[offset + 7] = lo; lo = lo >> 8;
    buf[offset + 6] = lo; lo = lo >> 8;
    buf[offset + 5] = lo; lo = lo >> 8;
    buf[offset + 4] = lo;
    let hi = Number((value >> 32n) & 0xffffffffn);
    buf[offset + 3] = hi; hi = hi >> 8;
    buf[offset + 2] = hi; hi = hi >> 8;
    buf[offset + 1] = hi; hi = hi >> 8;
    buf[offset] = hi;
    return offset + 8;
  }
  function writeBigUInt64LE(value, offset = 0) { return writeBigU_Int64LE(this, value, offset, 0n, 0xffffffffffffffffn); }
  function writeBigUInt64BE(value, offset = 0) { return writeBigU_Int64BE(this, value, offset, 0n, 0xffffffffffffffffn); }
  function writeBigInt64LE(value, offset = 0) {
    return writeBigU_Int64LE(this, value, offset, -0x8000000000000000n, 0x7fffffffffffffffn);
  }
  function writeBigInt64BE(value, offset = 0) {
    return writeBigU_Int64BE(this, value, offset, -0x8000000000000000n, 0x7fffffffffffffffn);
  }

  function writeFloatForwards(val, offset = 0) {
    val = +val;
    checkBounds(this, offset, 3);
    float32Array[0] = val;
    this[offset] = uInt8Float32Array[0];
    this[offset + 1] = uInt8Float32Array[1];
    this[offset + 2] = uInt8Float32Array[2];
    this[offset + 3] = uInt8Float32Array[3];
    return offset + 4;
  }
  function writeFloatBackwards(val, offset = 0) {
    val = +val;
    checkBounds(this, offset, 3);
    float32Array[0] = val;
    this[offset] = uInt8Float32Array[3];
    this[offset + 1] = uInt8Float32Array[2];
    this[offset + 2] = uInt8Float32Array[1];
    this[offset + 3] = uInt8Float32Array[0];
    return offset + 4;
  }
  function writeDoubleForwards(val, offset = 0) {
    val = +val;
    checkBounds(this, offset, 7);
    float64Array[0] = val;
    for (let i = 0; i < 8; i++) this[offset + i] = uInt8Float64Array[i];
    return offset + 8;
  }
  function writeDoubleBackwards(val, offset = 0) {
    val = +val;
    checkBounds(this, offset, 7);
    float64Array[0] = val;
    for (let i = 0; i < 8; i++) this[offset + i] = uInt8Float64Array[7 - i];
    return offset + 8;
  }

  const numeric = {
    readBigUInt64LE, readBigUInt64BE, readBigInt64LE, readBigInt64BE,
    readUIntLE, readUInt32LE, readUInt16LE, readUInt8, readUIntBE, readUInt32BE, readUInt16BE,
    readIntLE, readInt32LE, readInt16LE, readInt8, readIntBE, readInt32BE, readInt16BE,
    writeBigUInt64LE, writeBigUInt64BE, writeBigInt64LE, writeBigInt64BE,
    writeUIntLE, writeUInt32LE, writeUInt16LE, writeUInt8, writeUIntBE, writeUInt32BE, writeUInt16BE,
    writeIntLE, writeInt32LE, writeInt16LE, writeInt8, writeIntBE, writeInt32BE, writeInt16BE,
    readFloatLE: littleEndian ? readFloatForwards : readFloatBackwards,
    readFloatBE: littleEndian ? readFloatBackwards : readFloatForwards,
    readDoubleLE: littleEndian ? readDoubleForwards : readDoubleBackwards,
    readDoubleBE: littleEndian ? readDoubleBackwards : readDoubleForwards,
    writeFloatLE: littleEndian ? writeFloatForwards : writeFloatBackwards,
    writeFloatBE: littleEndian ? writeFloatBackwards : writeFloatForwards,
    writeDoubleLE: littleEndian ? writeDoubleForwards : writeDoubleBackwards,
    writeDoubleBE: littleEndian ? writeDoubleBackwards : writeDoubleForwards,
  };
  const numericNames = Object.keys(numeric);
  for (let i = 0; i < numericNames.length; i++) {
    const name = numericNames[i];
    proto[name] = numeric[name];
    // Lowercase `Uint` aliases (readUint8, writeBigUint64LE, ...).
    if (name.indexOf('UInt') !== -1) proto[name.replace('UInt', 'Uint')] = numeric[name];
  }

  // ---------------------------------------------------------------------------
  // SlowBuffer and module-level helpers.
  function SlowBuffer(size) {
    assertSize(size);
    return new FastBuffer(size);
  }
  Object.setPrototypeOf(SlowBuffer.prototype, U8Proto);
  Object.setPrototypeOf(SlowBuffer, U8);

  function toBytes(input, name) {
    if (isUint8Array(input)) return input;
    if (isTypedArray(input)) return new U8(input.buffer, input.byteOffset, input.byteLength);
    if (isAnyArrayBuffer(input)) return new U8(input);
    throw ERR_INVALID_ARG_TYPE(name, ['ArrayBuffer', 'Buffer', 'TypedArray'], input);
  }

  function isUtf8(input) {
    if (nativeBufIsUtf8 !== null) {
      const res = nativeBufIsUtf8(input);
      if (res >= 0) return res !== 0;
      throw ERR_INVALID_ARG_TYPE('input', ['ArrayBuffer', 'Buffer', 'TypedArray'], input);
    }
    const b = toBytes(input, 'input');
    const n = b.length;
    let i = 0;
    while (i < n) {
      const c = b[i];
      if (c < 0x80) { i++; continue; }
      let need, min;
      if (c >= 0xc2 && c <= 0xdf) { need = 1; min = 0x80; }
      else if (c >= 0xe0 && c <= 0xef) { need = 2; min = 0x800; }
      else if (c >= 0xf0 && c <= 0xf4) { need = 3; min = 0x10000; }
      else return false;
      if (i + need >= n) return false;
      let cp = c & (need === 1 ? 0x1f : need === 2 ? 0x0f : 0x07);
      for (let k = 1; k <= need; k++) {
        const cc = b[i + k];
        if ((cc & 0xc0) !== 0x80) return false;
        cp = (cp << 6) | (cc & 0x3f);
      }
      if (cp < min || cp > 0x10ffff || (cp >= 0xd800 && cp <= 0xdfff)) return false;
      i += need + 1;
    }
    return true;
  }

  function isAscii(input) {
    if (nativeBufIsAscii !== null) {
      const res = nativeBufIsAscii(input);
      if (res >= 0) return res !== 0;
      throw ERR_INVALID_ARG_TYPE('input', ['ArrayBuffer', 'Buffer', 'TypedArray'], input);
    }
    const b = toBytes(input, 'input');
    for (let i = 0, n = b.length; i < n; i++) if (b[i] > 0x7f) return false;
    return true;
  }

  const transcodeTargets = Object.create(null);
  transcodeTargets.ascii = 'ascii';
  transcodeTargets.latin1 = transcodeTargets.binary = 'latin1';
  transcodeTargets.ucs2 = transcodeTargets['ucs-2'] = transcodeTargets.utf16le = transcodeTargets['utf-16le'] = 'ucs2';
  transcodeTargets.utf8 = transcodeTargets['utf-8'] = 'utf8';

  function transcode(source, fromEncoding, toEncoding) {
    if (!isUint8Array(source)) throw ERR_INVALID_ARG_TYPE('source', ['Buffer', 'Uint8Array'], source);
    if (source.length === 0) return new FastBuffer();
    const from = transcodeTargets[String(fromEncoding).toLowerCase()] || String(fromEncoding);
    const to = transcodeTargets[String(toEncoding).toLowerCase()] || String(toEncoding);
    if (transcodeTargets[from] === undefined || transcodeTargets[to] === undefined) {
      const err = new Error('Unable to transcode Buffer [U_ILLEGAL_ARGUMENT_ERROR]');
      err.code = 'U_ILLEGAL_ARGUMENT_ERROR';
      err.errno = 1;
      throw err;
    }
    const str = from === 'utf8' ? utf8Slice(source, 0, source.length)
      : from === 'ucs2' ? ucs2Slice(source, 0, source.length)
        : from === 'latin1' ? latin1Slice(source, 0, source.length)
          : asciiSlice(source, 0, source.length);
    if (to === 'utf8') return fromUtf8(str);
    if (to === 'ucs2') return fromUcs2(str);
    // Single-byte targets: one '?' per unrepresentable code point.
    const limit = to === 'ascii' ? 0x7f : 0xff;
    const out = new FastBuffer(str.length);
    let j = 0;
    for (let i = 0; i < str.length; i++) {
      let c = str.charCodeAt(i);
      if (c >= 0xd800 && c <= 0xdbff && i + 1 < str.length && (str.charCodeAt(i + 1) & 0xfc00) === 0xdc00) {
        i++;
        c = 0x110000;
      }
      out[j++] = c > limit ? 0x3f : c;
    }
    return j === out.length ? out : new FastBuffer(out.buffer, 0, j);
  }

  function resolveObjectURL() {
    return undefined;
  }

  const constants = {};
  Object.defineProperties(constants, {
    MAX_LENGTH: { value: kMaxLength, writable: false, enumerable: true },
    MAX_STRING_LENGTH: { value: kStringMaxLength, writable: false, enumerable: true },
  });

  const bufferModule = {
    Buffer,
    SlowBuffer,
    transcode,
    isUtf8,
    isAscii,
    kMaxLength,
    kStringMaxLength,
    btoa: globalThis.btoa,
    atob: globalThis.atob,
    constants,
    INSPECT_MAX_BYTES: 50,
    Blob: globalThis.Blob,
    resolveObjectURL,
    File: globalThis.File,
  };
  Object.defineProperty(bufferModule, 'INSPECT_MAX_BYTES', {
    configurable: true, enumerable: true,
    get() { return INSPECT_MAX_BYTES; },
    set(val) { validateNumber(val, 'INSPECT_MAX_BYTES', 0); INSPECT_MAX_BYTES = val; },
  });

  Object.defineProperty(globalThis, 'Buffer', { value: Buffer, writable: true, configurable: true, enumerable: false });
  core.Buffer = Buffer;
  core.FastBuffer = FastBuffer;
  core.buffer = bufferModule;
  core.bufferInternals = {
    isUint8Array, isAnyArrayBuffer, normalizeEncoding, getEncodingOps, utf8Length, fromString,
  };
})();
