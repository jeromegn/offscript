// node:string_decoder — decodes Buffer chunks into strings without splitting
// multi-byte characters across chunk boundaries.
//
// Node implements the state machine natively (src/string_decoder.cc). This is
// a JS port of that algorithm, so chunking behaviour (including how invalid or
// truncated UTF-8 becomes U+FFFD, and the legacy lastChar/lastNeed/lastTotal
// accessors) matches Node. Complete runs are decoded with one bulk call; only
// the 1..4 byte incomplete tail is buffered between writes.

import { Buffer } from 'node:buffer';

const kState = Symbol('kNativeDecoder');
// Size of the incomplete-character buffer (kIncompleteCharactersEnd).
const kIncompleteSize = 4;

const UTF8 = 0;
const UCS2 = 1;
const BASE64 = 2;
const BASE64URL = 3;
const OTHER = 4;

const utf8Decoder = new TextDecoder('utf-8');

const encodingKinds = {
  __proto__: null,
  utf8: UTF8,
  utf16le: UCS2,
  base64: BASE64,
  base64url: BASE64URL,
  latin1: OTHER,
  hex: OTHER,
  ascii: OTHER,
};

const encodingAliases = {
  __proto__: null,
  'utf8': 'utf8',
  'utf-8': 'utf8',
  'ucs2': 'utf16le',
  'ucs-2': 'utf16le',
  'utf16le': 'utf16le',
  'utf-16le': 'utf16le',
  'latin1': 'latin1',
  'binary': 'latin1',
  'base64': 'base64',
  'base64url': 'base64url',
  'hex': 'hex',
  'ascii': 'ascii',
};

function normalizeEncoding(enc) {
  if (enc == null || enc === '' || enc === 'utf8' || enc === 'utf-8')
    return 'utf8';
  if (typeof enc !== 'string') return undefined;
  const direct = encodingAliases[enc];
  if (direct !== undefined) return direct;
  return encodingAliases[enc.toLowerCase()];
}

function nodeErrorToString() {
  return `${this.name} [${this.code}]: ${this.message}`;
}

function makeNodeError(Ctor, code, message) {
  const err = new Ctor(message);
  Object.defineProperty(err, 'toString', {
    __proto__: null,
    value: nodeErrorToString,
    writable: true,
    enumerable: false,
    configurable: true,
  });
  err.code = code;
  return err;
}

function describeReceived(value) {
  if (value == null) return ` Received ${value}`;
  if (typeof value === 'function') return ` Received function ${value.name}`;
  if (typeof value === 'object') {
    const ctor = value.constructor;
    if (ctor && typeof ctor.name === 'string' && ctor.name !== '')
      return ` Received an instance of ${ctor.name}`;
    return ' Received [Object: null prototype]';
  }
  if (typeof value === 'string') {
    return ` Received type string ('${value.length > 28 ? `${value.slice(0, 25)}...` : value}')`;
  }
  let inspected;
  if (typeof value === 'bigint') inspected = `${value}n`;
  else if (typeof value === 'number' && Object.is(value, -0)) inspected = '-0';
  else inspected = String(value);
  if (inspected.length > 28) inspected = `${inspected.slice(0, 25)}...`;
  return ` Received type ${typeof value} (${inspected})`;
}

// Decodes bytes [start, end) of `bytes` (a Uint8Array) in `encoding`.
function makeString(bytes, start, end, state) {
  if (start === end) return '';
  if (state.kind === UTF8) {
    return utf8Decoder.decode(
      start === 0 && end === bytes.length ? bytes : bytes.subarray(start, end));
  }
  let view = bytes;
  if (!Buffer.isBuffer(view))
    view = Buffer.from(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  return view.toString(state.encoding, start, end);
}

function asBytes(buf) {
  if (buf instanceof Uint8Array) return buf;
  return new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength);
}

function decode(state, data) {
  let start = 0;
  const len = data.length;
  const kind = state.kind;

  if (kind === OTHER) return makeString(data, 0, len, state);

  let prepend = null;
  if (state.missing > 0) {
    const incomplete = state.lastChar;
    if (kind === UTF8) {
      // An incomplete character is finished by continuation bytes only; a
      // non-continuation byte ends it early and starts a new character.
      for (let i = 0; i < len && i < state.missing; ++i) {
        if ((data[i] & 0xC0) !== 0x80) {
          state.missing = 0;
          for (let k = 0; k < i; k++) incomplete[state.buffered + k] = data[k];
          state.buffered += i;
          start = i;
          break;
        }
      }
    }
    const found = Math.min(len - start, state.missing);
    for (let k = 0; k < found; k++) incomplete[state.buffered + k] = data[start + k];
    start += found;
    state.missing -= found;
    state.buffered += found;

    if (state.missing === 0) {
      prepend = makeString(incomplete, 0, state.buffered, state);
      state.buffered = 0;
    }
  }

  if (start === len) return prepend === null ? '' : prepend;

  let end = len;
  if (kind === UTF8) {
    if (data[end - 1] & 0x80) {
      // Ended on a non-ASCII byte: find where its character begins.
      for (let i = end - 1; ; --i) {
        state.buffered++;
        if ((data[i] & 0xC0) === 0x80) {
          if (state.buffered >= 4 || i === start) {
            state.buffered = 0;
            break;
          }
        } else {
          const lead = data[i];
          if ((lead & 0xE0) === 0xC0) state.missing = 2;
          else if ((lead & 0xF0) === 0xE0) state.missing = 3;
          else if ((lead & 0xF8) === 0xF0) state.missing = 4;
          else {
            state.buffered = 0;
            break;
          }
          if (state.buffered >= state.missing) {
            state.missing = 0;
            state.buffered = 0;
          }
          state.missing -= state.buffered;
          break;
        }
      }
    }
  } else if (kind === UCS2) {
    if (((end - start) & 1) === 1) {
      state.buffered = 1;
      state.missing = 1;
    } else if ((data[end - 1] & 0xFC) === 0xD8) {
      // Trailing high surrogate: wait for its pair.
      state.buffered = 2;
      state.missing = 2;
    }
  } else {
    state.buffered = (end - start) % 3;
    if (state.buffered > 0) state.missing = 3 - state.buffered;
  }

  if (state.buffered > 0) {
    end -= state.buffered;
    const incomplete = state.lastChar;
    for (let k = 0; k < state.buffered; k++) incomplete[k] = data[end + k];
  }

  const body = makeString(data, start, end, state);
  return prepend === null ? body : prepend + body;
}

function flush(state) {
  if (state.kind === UCS2 && (state.buffered & 1) === 1) {
    // Ignore a single trailing byte.
    state.missing--;
    state.buffered--;
  }
  if (state.buffered === 0) return '';
  const ret = makeString(state.lastChar, 0, state.buffered, state);
  state.missing = 0;
  state.buffered = 0;
  return ret;
}

function StringDecoder(encoding) {
  this.encoding = normalizeEncoding(encoding);
  if (this.encoding === undefined) {
    throw makeNodeError(TypeError, 'ERR_UNKNOWN_ENCODING',
                        `Unknown encoding: ${encoding}`);
  }
  this[kState] = {
    encoding: this.encoding,
    kind: encodingKinds[this.encoding],
    lastChar: Buffer.alloc(kIncompleteSize),
    missing: 0,
    buffered: 0,
  };
}

StringDecoder.prototype.write = function write(buf) {
  if (typeof buf === 'string')
    return buf;
  if (!ArrayBuffer.isView(buf)) {
    throw makeNodeError(TypeError, 'ERR_INVALID_ARG_TYPE',
      'The "buf" argument must be an instance of Buffer, TypedArray, or ' +
      `DataView.${describeReceived(buf)}`);
  }
  const state = this[kState];
  if (!state) {
    throw makeNodeError(TypeError, 'ERR_INVALID_THIS',
                        'Value of "this" must be of type StringDecoder');
  }
  return decode(state, asBytes(buf));
};

StringDecoder.prototype.end = function end(buf) {
  const ret = buf === undefined ? '' : this.write(buf);
  const state = this[kState];
  if (state.buffered > 0)
    return ret + flush(state);
  return ret;
};

/* Everything below this line is undocumented legacy stuff. */
StringDecoder.prototype.text = function text(buf, offset) {
  const state = this[kState];
  state.missing = 0;
  state.buffered = 0;
  return this.write(buf.slice(offset));
};

Object.defineProperties(StringDecoder.prototype, {
  lastChar: {
    __proto__: null,
    configurable: true,
    enumerable: true,
    get() {
      return this[kState].lastChar;
    },
  },
  lastNeed: {
    __proto__: null,
    configurable: true,
    enumerable: true,
    get() {
      return this[kState].missing;
    },
  },
  lastTotal: {
    __proto__: null,
    configurable: true,
    enumerable: true,
    get() {
      return this[kState].buffered + this[kState].missing;
    },
  },
});

export { StringDecoder };
export default { StringDecoder };
