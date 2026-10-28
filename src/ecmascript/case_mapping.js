// Unicode 17.0 default uppercase mapping. The scalar table lookup is guest
// Wasm; this wrapper preserves UTF-16 code units and only materializes output
// after the first code point changes.
(function () {
  var defineProperty = Object.defineProperty;
  var stringPrototype = String.prototype;
  var toString = JAWSM.ToString;
  var TypeErrorIntrinsic = TypeError;
  var charCodeAt = String.prototype.charCodeAt;
  var fromCharCode = String.fromCharCode;
  var stringSlice = String.prototype.slice;
  var arrayJoin = Array.prototype.join;
  var callFunction = Function.prototype.call.bind(Function.prototype.call);
  var defineArrayDataProperty = __es.define_array_data_property;
  var uppercaseScalar = __es.uppercase_scalar;
  var uppercaseExpansionLength = __es.uppercase_expansion_length;
  var uppercaseExpansionValue = __es.uppercase_expansion_value;

  function codeAt(string, index) {
    return callFunction(charCodeAt, string, index);
  }

  function pointString(point) {
    if (point < 0x10000) return fromCharCode(point);
    point -= 0x10000;
    return fromCharCode(0xD800 + (point >> 10), 0xDC00 + (point & 0x3FF));
  }

  function makeWriter() {
    var chunks = [];
    var chunkCount = 0;
    var chunk = '';
    function appendRange(string, start, end) {
      while (start < end) {
        var size = end - start;
        var room = 256 - chunk.length;
        if (size > room) size = room;
        chunk += callFunction(stringSlice, string, start, start + size);
        start += size;
        if (chunk.length === 256) {
          defineArrayDataProperty(chunks, chunkCount++, chunk);
          chunk = '';
        }
      }
    }
    function append(string) { appendRange(string, 0, string.length); }
    function appendPoint(point) { append(pointString(point)); }
    function finish(tail) {
      append(tail);
      if (chunk !== '') defineArrayDataProperty(chunks, chunkCount++, chunk);
      return callFunction(arrayJoin, chunks, '');
    }
    return {appendRange: appendRange, appendPoint: appendPoint, finish: finish};
  }

  var toUpperCase = ({ toUpperCase() {
    'use strict';
    if (this === null || this === undefined) throw new TypeErrorIntrinsic('String.prototype.toUpperCase called on null or undefined');
    var input = toString(this);
    var length = input.length;
    var writer;
    var runStart = 0;
    for (var index = 0; index < length;) {
      var first = codeAt(input, index);
      var point = first;
      var nextIndex = index + 1;
      if (first >= 0xD800 && first <= 0xDBFF && nextIndex < length) {
        var second = codeAt(input, nextIndex);
        if (second >= 0xDC00 && second <= 0xDFFF) {
          point = 0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00);
          nextIndex++;
        }
      }

      var mapped;
      if (point >= 0x61 && point <= 0x7A) mapped = point - 0x20;
      else if (point < 0x80) mapped = point;
      else mapped = uppercaseScalar(point);

      if (mapped === point) {
        index = nextIndex;
        continue;
      }
      if (writer === undefined) writer = makeWriter();
      writer.appendRange(input, runStart, index);
      if (mapped >= 0) {
        writer.appendPoint(mapped);
      } else {
        var entry = -mapped;
        var expansionLength = uppercaseExpansionLength(entry);
        for (var part = 0; part < expansionLength; part++) {
          writer.appendPoint(uppercaseExpansionValue(entry, part));
        }
      }
      index = nextIndex;
      runStart = index;
    }
    return writer === undefined ? input :
      writer.finish(callFunction(stringSlice, input, runStart, length));
  }}).toUpperCase;

  defineProperty(stringPrototype, 'toUpperCase', {
    value: toUpperCase, writable: true, enumerable: false, configurable: true
  });
}());
