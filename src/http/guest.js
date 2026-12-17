// HTTP packets and request lifetime state. ES builtins are shared.
var __fsHandler = null;
var __fsRequests = Object.create(null), __fsPending = Object.create(null), __fsBodies = Object.create(null), __fsResponses = Object.create(null), __fsNextId = 1;
function ByteBuffer(size) {
  if (size < 0 || size > 16777216 || size !== Math.floor(size)) throw new RangeError('ByteBuffer size');
  this._data = __native.bytes_new(size); this._offset = 0; this.byteLength = size;
}
function __fsView(data, offset, length) {
  var b = Object.create(ByteBuffer.prototype); b._data = __native.bytes_wrap ? __native.bytes_wrap(data) : data; b._offset = offset; b.byteLength = length; return b;
}
ByteBuffer.prototype.get = function (i) {
  if (i < 0 || i >= this.byteLength || i !== Math.floor(i)) throw new RangeError('ByteBuffer index');
  return __native.bytes_get(this._data, this._offset + i);
};
ByteBuffer.prototype.set = function (i, v) {
  if (i < 0 || i >= this.byteLength || i !== Math.floor(i)) throw new RangeError('ByteBuffer index');
  __native.bytes_set(this._data, this._offset + i, v);
};
ByteBuffer.prototype.slice = function (start, end) {
  start = start === undefined ? 0 : start; end = end === undefined ? this.byteLength : end;
  if (start !== Math.floor(start) || end !== Math.floor(end) || start < 0 || end < start || end > this.byteLength) throw new RangeError('ByteBuffer slice');
  return __fsView(this._data, this._offset + start, end - start);
};
ByteBuffer.prototype.copy = function () { return ByteBuffer.concat([this]); };
ByteBuffer.concat = function (parts) {
  var length = 0, i; for (i = 0; i < parts.length; i++) length += parts[i].byteLength;
  var result = new ByteBuffer(length), at = 0;
  for (i = 0; i < parts.length; i++) {
    var p = parts[i]; __native.bytes_copy(result._data, at, p._data, p._offset, p.byteLength); at += p.byteLength;
  } return result;
};
function TextEncoder() {}
TextEncoder.prototype.encode = function (text) {
  text = text === undefined ? '' : '' + text;
  if (text.length > 5592405) throw new RangeError('Text encoding limit');
  if (__native.utf8_encode) { var data = __native.utf8_encode(text); return __fsView(data, 0, __native.bytes_length(data)); }
  var b = new ByteBuffer(text.length * 3), n = 0;
  for (var i = 0; i < text.length; i++) {
    var c = text.charCodeAt(i);
    if (c >= 55296 && c <= 56319) {
      var low = text.charCodeAt(i + 1);
      if (low >= 56320 && low <= 57343) { c = 65536 + ((c - 55296) << 10) + low - 56320; i++; }
      else c = 65533;
    } else if (c >= 56320 && c <= 57343) c = 65533;
    if (c < 128) b.set(n++, c);
    else if (c < 2048) { b.set(n++, 192 | (c >> 6)); b.set(n++, 128 | (c & 63)); }
    else if (c < 65536) { b.set(n++, 224 | (c >> 12)); b.set(n++, 128 | ((c >> 6) & 63)); b.set(n++, 128 | (c & 63)); }
    else { b.set(n++, 240 | (c >> 18)); b.set(n++, 128 | ((c >> 12) & 63)); b.set(n++, 128 | ((c >> 6) & 63)); b.set(n++, 128 | (c & 63)); }
  } return b.slice(0, n);
};
function __fsFromBufferSource(value) {
  if (!__native.bytes_from_buffer || value === null || typeof value !== 'object') return null;
  var buf = null, off = 0, len = 0;
  if (typeof ArrayBuffer === 'function') {
    if (value instanceof ArrayBuffer) { buf = value; len = value.byteLength; }
    else if (ArrayBuffer.isView(value) && value.buffer instanceof ArrayBuffer) {
      buf = value.buffer; off = value.byteOffset; len = value.byteLength;
    }
  }
  if (buf === null) return null;
  var data = __native.bytes_from_buffer(buf, off, len);
  if (data === 1) throw new TypeError('ArrayBuffer is detached');
  if (data === 2) throw new RangeError('BufferSource out of range');
  return __fsView(data, 0, len);
}
function TextDecoder() {}
TextDecoder.prototype.decode = function (b) {
  if (b === undefined) return '';
  if (!(b instanceof ByteBuffer)) { var v = __fsFromBufferSource(b); if (v !== null) b = v; }
  if (__native.utf8_decode) return __native.utf8_decode(b._data, b._offset, b.byteLength);
  var result = [], i = 0;
  if (b.byteLength >= 3 && b.get(0) === 239 && b.get(1) === 187 && b.get(2) === 191) i = 3;
  while (i < b.byteLength) {
    var c = b.get(i++), need = 0, minimum = 0, cp = c;
    if (c >= 194 && c <= 223) { need = 1; minimum = 128; cp = c & 31; }
    else if (c >= 224 && c <= 239) { need = 2; minimum = 2048; cp = c & 15; }
    else if (c >= 240 && c <= 244) { need = 3; minimum = 65536; cp = c & 7; }
    else if (c >= 128) cp = 65533;
    var valid = true;
    for (var j = 0; j < need; j++) {
      if (i >= b.byteLength) { valid = false; break; }
      var next = b.get(i);
      if (next < 128 || next > 191 || (j === 0 && ((c === 224 && next < 160) || (c === 237 && next > 159) || (c === 240 && next < 144) || (c === 244 && next > 143)))) { valid = false; break; }
      i++; cp = (cp << 6) | (next & 63);
    }
    if (!valid || (need && cp < minimum) || cp > 1114111 || (cp >= 55296 && cp <= 57343)) cp = 65533;
    if (cp > 65535) { cp -= 65536; result.push(String.fromCharCode(55296 + (cp >> 10))); result.push(String.fromCharCode(56320 + (cp & 1023))); }
    else result.push(String.fromCharCode(cp));
  }
  return result.join('');
};
var __fsEncoder = new TextEncoder(), __fsDecoder = new TextDecoder();
