// URI encoding and decoding builtins. Keep mutable guest intrinsics captured
// and work directly in UTF-16 so malformed surrogate/UTF-8 input is rejected.
(function () {
  var globalObject = globalThis;
  var defineProperty = Object.defineProperty;
  var toString = JAWSM.ToString;
  var URIErrorIntrinsic = URIError;
  var charCodeAt = String.prototype.charCodeAt;
  var fromCharCode = String.fromCharCode;
  var stringSlice = String.prototype.slice;
  var stringIndexOf = String.prototype.indexOf;
  var join = Array.prototype.join;
  var callFunction = Function.prototype.call.bind(Function.prototype.call);
  var defineArrayDataProperty = __es.define_array_data_property;
  var hex = '0123456789ABCDEF';

  function isReservedURI(code) {
    return code === 59 || code === 47 || code === 63 || code === 58 || code === 64 ||
      code === 38 || code === 61 || code === 43 || code === 36 || code === 44 || code === 35;
  }

  function codeAt(string, index) {
    return callFunction(charCodeAt, string, index);
  }

  function pushChunk(chunks, count, chunk) {
    defineArrayDataProperty(chunks, count, chunk);
    return count + 1;
  }

  function joinChunks(chunks, count, tail) {
    if (tail !== '') count = pushChunk(chunks, count, tail);
    return callFunction(join, chunks, '');
  }

  function makeChunkWriter() {
    var chunks = [];
    var count = 0;
    var chunk = '';
    function appendRange(string, start, end) {
      while (start < end) {
        var room = 256 - chunk.length;
        var size = end - start;
        if (size > room) size = room;
        chunk += callFunction(stringSlice, string, start, start + size);
        start += size;
        if (chunk.length === 256) {
          count = pushChunk(chunks, count, chunk);
          chunk = '';
        }
      }
    }
    return {
      append: function (string) { appendRange(string, 0, string.length); },
      appendRange: appendRange,
      finish: function () { return joinChunks(chunks, count, chunk); }
    };
  }

  function hexValue(code) {
    if (code >= 48 && code <= 57) return code - 48;
    if (code >= 65 && code <= 70) return code - 55;
    if (code >= 97 && code <= 102) return code - 87;
    return -1;
  }

  function percentByte(byte) {
    return '%' + hex[(byte >> 4) & 15] + hex[byte & 15];
  }

  function isSafe(code, component) {
    if ((code >= 65 && code <= 90) || (code >= 97 && code <= 122) ||
        (code >= 48 && code <= 57)) return true;
    if (code === 45 || code === 95 || code === 46 || code === 33 ||
        code === 126 || code === 42 || code === 39 || code === 40 || code === 41) return true;
    if (component) return false;
    return code === 59 || code === 44 || code === 47 || code === 63 ||
      code === 58 || code === 64 || code === 38 || code === 61 ||
      code === 43 || code === 36 || code === 35;
  }

  function encode(value, component) {
    var input = toString(value);
    var length = input.length;
    var index = 0;
    while (index < length) {
      var safeCode = codeAt(input, index);
      if (safeCode >= 0x80 || !isSafe(safeCode, component)) break;
      index++;
    }
    if (index === length) return input;

    var writer = makeChunkWriter();
    var runStart = 0;
    while (index < length) {
      var first = codeAt(input, index);
      if (first < 0x80 && isSafe(first, component)) {
        index++;
        continue;
      }
      writer.appendRange(input, runStart, index);
      var point = first;
      if (first >= 0xD800 && first <= 0xDBFF) {
        if (index + 1 >= length) throw new URIErrorIntrinsic('URI malformed');
        var second = codeAt(input, index + 1);
        if (second < 0xDC00 || second > 0xDFFF) throw new URIErrorIntrinsic('URI malformed');
        point = 0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00);
        index += 2;
      } else if (first >= 0xDC00 && first <= 0xDFFF) {
        throw new URIErrorIntrinsic('URI malformed');
      } else {
        index++;
      }

      if (point < 0x80) {
        writer.append(percentByte(point));
      } else if (point < 0x800) {
        writer.append(percentByte(0xC0 | (point >> 6)) + percentByte(0x80 | (point & 0x3F)));
      } else if (point < 0x10000) {
        writer.append(percentByte(0xE0 | (point >> 12)) + percentByte(0x80 | ((point >> 6) & 0x3F)) +
          percentByte(0x80 | (point & 0x3F)));
      } else {
        writer.append(percentByte(0xF0 | (point >> 18)) + percentByte(0x80 | ((point >> 12) & 0x3F)) +
          percentByte(0x80 | ((point >> 6) & 0x3F)) + percentByte(0x80 | (point & 0x3F)));
      }
      runStart = index;
    }
    writer.appendRange(input, runStart, length);
    return writer.finish();
  }

  function decode(value, component) {
    var input = toString(value);
    var length = input.length;
    var firstEscape = callFunction(stringIndexOf, input, '%');
    if (firstEscape < 0) return input;

    var writer = makeChunkWriter();
    var runStart = 0;
    for (var index = firstEscape; index < length;) {
      var current = codeAt(input, index);
      if (current !== 37) {
        index++;
        continue;
      } else {
        writer.appendRange(input, runStart, index);
        if (index + 2 >= length) throw new URIErrorIntrinsic('URI malformed');
        var high = hexValue(codeAt(input, index + 1));
        var low = hexValue(codeAt(input, index + 2));
        if (high < 0 || low < 0) throw new URIErrorIntrinsic('URI malformed');
        var first = (high << 4) | low;
        var point;
        var byteCount;
        var minimum;
        if (first < 0x80) { point = first; byteCount = 1; minimum = 0; }
        else if (first >= 0xC2 && first <= 0xDF) { point = first & 0x1F; byteCount = 2; minimum = 0x80; }
        else if (first >= 0xE0 && first <= 0xEF) { point = first & 0x0F; byteCount = 3; minimum = 0x800; }
        else if (first >= 0xF0 && first <= 0xF4) { point = first & 0x07; byteCount = 4; minimum = 0x10000; }
        else throw new URIErrorIntrinsic('URI malformed');

        var cursor = index + 3;
        for (var continuation = 1; continuation < byteCount; continuation++) {
          if (cursor + 2 >= length || codeAt(input, cursor) !== 37) throw new URIErrorIntrinsic('URI malformed');
          high = hexValue(codeAt(input, cursor + 1));
          low = hexValue(codeAt(input, cursor + 2));
          if (high < 0 || low < 0) throw new URIErrorIntrinsic('URI malformed');
          var next = (high << 4) | low;
          if (next < 0x80 || next > 0xBF) throw new URIErrorIntrinsic('URI malformed');
          point = (point << 6) | (next & 0x3F);
          cursor += 3;
        }
        if (point < minimum || point > 0x10FFFF || (point >= 0xD800 && point <= 0xDFFF)) {
          throw new URIErrorIntrinsic('URI malformed');
        }

        if (!component && byteCount === 1 && isReservedURI(point)) {
          writer.appendRange(input, index, index + 3);
        } else if (point < 0x10000) {
          writer.append(fromCharCode(point));
        } else {
          point -= 0x10000;
          writer.append(fromCharCode(0xD800 + (point >> 10), 0xDC00 + (point & 0x3FF)));
        }
        index = cursor;
        runStart = index;
      }
    }
    writer.appendRange(input, runStart, length);
    return writer.finish();
  }

  var encodeURIIntrinsic = ({ encodeURI(uri) { return encode(uri, false); } }).encodeURI;
  var encodeURIComponentIntrinsic = ({ encodeURIComponent(uriComponent) { return encode(uriComponent, true); } }).encodeURIComponent;
  var decodeURIIntrinsic = ({ decodeURI(uri) { return decode(uri, false); } }).decodeURI;
  var decodeURIComponentIntrinsic = ({ decodeURIComponent(encodedURI) { return decode(encodedURI, true); } }).decodeURIComponent;

  defineProperty(globalObject, 'encodeURI', {
    value: encodeURIIntrinsic, writable: true, enumerable: false, configurable: true
  });
  defineProperty(globalObject, 'encodeURIComponent', {
    value: encodeURIComponentIntrinsic, writable: true, enumerable: false, configurable: true
  });
  defineProperty(globalObject, 'decodeURI', {
    value: decodeURIIntrinsic, writable: true, enumerable: false, configurable: true
  });
  defineProperty(globalObject, 'decodeURIComponent', {
    value: decodeURIComponentIntrinsic, writable: true, enumerable: false, configurable: true
  });
}());
