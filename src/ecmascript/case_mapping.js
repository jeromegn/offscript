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
  var lowercaseScalar = __es.lowercase_scalar;
  var lowercaseExpansionLength = __es.lowercase_expansion_length;
  var lowercaseExpansionValue = __es.lowercase_expansion_value;
  // String.prototype.toUpperCase and toLowerCase are native built-ins
  // (String_toUpperCase in vendor/jawsm/src/wasm.rs) that map strings of
  // units below 0x100 mapping within one byte, and call the functions below
  // with the converted string as receiver for the rest.
  var caseMethod = JAWSM.StringCaseMethod;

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


  // Unicode 17 property checks are backed by compact immutable Wasm ranges.
  var unicodeIsCased = __es.unicode_is_cased;
  var unicodeIsCaseIgnorable = __es.unicode_is_case_ignorable;
  function isCased(point) { return unicodeIsCased(point); }
  function isCaseIgnorable(point) { return unicodeIsCaseIgnorable(point); }
  function pointBefore(string, index) {
    var last = codeAt(string, index - 1);
    if (last >= 0xDC00 && last <= 0xDFFF && index > 1) {
      var high = codeAt(string, index - 2);
      if (high >= 0xD800 && high <= 0xDBFF) return 0x10000 + ((high - 0xD800) << 10) + (last - 0xDC00);
    }
    return last;
  }
  function pointAfter(string, index) {
    var first = codeAt(string, index);
    if (first >= 0xD800 && first <= 0xDBFF && index + 1 < string.length) {
      var low = codeAt(string, index + 1);
      if (low >= 0xDC00 && low <= 0xDFFF) return 0x10000 + ((first - 0xD800) << 10) + (low - 0xDC00);
    }
    return first;
  }
  function finalSigma(string, index) {
    var cursor = index;
    var hasPrecedingCased = false;
    while (cursor > 0) {
      var before = pointBefore(string, cursor);
      if (isCaseIgnorable(before)) cursor -= before > 0xFFFF ? 2 : 1;
      else { if (!isCased(before)) return false; hasPrecedingCased = true; break; }
    }
    if (!hasPrecedingCased) return false;
    cursor = index + 1;
    while (cursor < string.length) {
      var after = pointAfter(string, cursor);
      if (isCaseIgnorable(after)) cursor += after > 0xFFFF ? 2 : 1;
      else return !isCased(after);
    }
    return true;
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

  var toLowerCase = ({ toLowerCase() {
    'use strict';
    if (this === null || this === undefined) throw new TypeErrorIntrinsic('String.prototype.toLowerCase called on null or undefined');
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
      if (point === 0x03A3 && finalSigma(input, index)) mapped = 0x03C2;
      else if (point >= 0x41 && point <= 0x5A) mapped = point + 0x20;
      else if (point < 0x80) mapped = point;
      else mapped = lowercaseScalar(point);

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
        var expansionLength = lowercaseExpansionLength(entry);
        for (var part = 0; part < expansionLength; part++) {
          writer.appendPoint(lowercaseExpansionValue(entry, part));
        }
      }
      index = nextIndex;
      runStart = index;
    }
    return writer === undefined ? input :
      writer.finish(callFunction(stringSlice, input, runStart, length));
  }}).toLowerCase;

  toUpperCase = caseMethod(0, toUpperCase);
  toLowerCase = caseMethod(1, toLowerCase);

  // No locale-specific tailoring is implemented, so the locale-sensitive
  // methods use the default mappings (the locales argument is ignored).
  var toLocaleUpperCase = ({ toLocaleUpperCase() {
    'use strict';
    return callFunction(toUpperCase, this);
  }}).toLocaleUpperCase;

  var toLocaleLowerCase = ({ toLocaleLowerCase() {
    'use strict';
    return callFunction(toLowerCase, this);
  }}).toLocaleLowerCase;

  defineProperty(stringPrototype, 'toUpperCase', {
    value: toUpperCase, writable: true, enumerable: false, configurable: true
  });
  defineProperty(stringPrototype, 'toLowerCase', {
    value: toLowerCase, writable: true, enumerable: false, configurable: true
  });
  defineProperty(stringPrototype, 'toLocaleUpperCase', {
    value: toLocaleUpperCase, writable: true, enumerable: false, configurable: true
  });
  defineProperty(stringPrototype, 'toLocaleLowerCase', {
    value: toLocaleLowerCase, writable: true, enumerable: false, configurable: true
  });
}());
