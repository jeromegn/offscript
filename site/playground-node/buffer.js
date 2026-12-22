// The playground runtime supplies UTF-8, hex and base64 codecs on typed arrays.
function encoding(name) {
  switch (String(name || 'utf8').toLowerCase()) {
    case 'utf8': case 'utf-8': return 'utf8';
    case 'binary': case 'latin1': return 'latin1';
    case 'ascii': return 'ascii';
    case 'hex': return 'hex';
    case 'base64': case 'base64url': return name.toLowerCase();
    default: throw new TypeError('Unknown encoding ' + name);
  }
}

const encoder = new TextEncoder();
const decoder = new TextDecoder('utf-8', { ignoreBOM: true });

function decode(text, name) {
  switch (encoding(name)) {
    case 'utf8': return encoder.encode(text);
    case 'hex': {
      let len = 0;
      while (len < text.length && '0123456789abcdefABCDEF'.includes(text[len])) ++len;
      return Uint8Array.fromHex(text.slice(0, len - len % 2));
    }
    case 'base64': case 'base64url':
      return Uint8Array.fromBase64(text.replaceAll('-', '+').replaceAll('_', '/'));
    default: {
      const bytes = new Uint8Array(text.length);
      for (let i = 0; i < text.length; ++i) bytes[i] = text.charCodeAt(i);
      return bytes;
    }
  }
}

export class Buffer extends Uint8Array {
  static from(source, offsetOrEncoding, length) {
    if (typeof source === 'string') {
      const data = decode(source, offsetOrEncoding);
      return new Buffer(data.buffer, data.byteOffset, data.byteLength);
    }
    if (source instanceof ArrayBuffer) return new Buffer(source, offsetOrEncoding, length);
    if (source && source.type === 'Buffer') source = source.data;
    if (ArrayBuffer.isView(source) || Array.isArray(source)) return new Buffer(source);
    throw new TypeError('Expected a string, byte array or ArrayBuffer');
  }

  static isBuffer(value) { return value instanceof Buffer; }
  static isEncoding(name) {
    if (!name || typeof name !== 'string') return false;
    try { encoding(name); return true; } catch { return false; }
  }

  static byteLength(value, name) {
    return typeof value === 'string' ? decode(value, name).length : value.byteLength;
  }

  static alloc(size, fill = 0, enc) {
    if (!Number.isInteger(size) || size < 0) throw new RangeError('Invalid buffer size');
    const result = new Buffer(size);
    if (typeof fill === 'string') fill = Buffer.from(fill, enc);
    if (fill instanceof Uint8Array) {
      result.set(fill.length > size ? fill.subarray(0, size) : fill);
      for (let i = fill.length; i && i < size; i *= 2) result.copyWithin(i, 0, i);
    } else if (fill) result.fill(fill);
    return result;
  }

  static allocUnsafe(size) { return Buffer.alloc(size); }

  static concat(list, length = list.reduce((total, item) => total + item.length, 0)) {
    const result = Buffer.alloc(length);
    let offset = 0;
    for (const item of list) {
      if (offset >= length) break;
      result.set(item.length > length - offset ? item.subarray(0, length - offset) : item, offset);
      offset += item.length;
    }
    return result;
  }

  equals(other) {
    return this.length === other.length && this.every((value, i) => value === other[i]);
  }

  slice(start, end) { return this.subarray(start, end); }
  toJSON() { return { type: 'Buffer', data: Array.from(this) }; }
  toString(name, start = 0, end = this.length) {
    const view = start === 0 && end === this.length ? this : this.subarray(Math.max(start, 0), Math.max(end, 0));
    const codec = encoding(name);
    switch (codec) {
      case 'utf8': return decoder.decode(view);
      case 'hex': return view.toHex();
      case 'base64': return view.toBase64();
      case 'base64url': return view.toBase64({alphabet: 'base64url', omitPadding: true});
      default: {
        let text = '';
        const mask = codec === 'ascii' ? 127 : 255;
        for (const b of view) text += String.fromCharCode(b & mask);
        return text;
      }
    }
  }
}

export default { Buffer };
