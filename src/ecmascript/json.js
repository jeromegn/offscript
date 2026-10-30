// JSON implementation shared by the shared Wasm runtime; no host serialization.
var JSON = {};
JSON.parse = (function () {
  var invoke = Function.prototype.call.bind(Function.prototype.call);
  var arrayJoin = Array.prototype.join;
  var stringSlice = String.prototype.slice, stringIndexOf = String.prototype.indexOf;
  var stringCharCodeAt = String.prototype.charCodeAt, stringFromCharCode = String.fromCharCode;
  var toString = __es.to_string, defineDataProperty = __es.json_define_data_property;
  var defineArrayDataProperty = __es.define_array_data_property;
  var objectKeys = Object.keys;
  var defineProperty = Reflect.defineProperty, deleteProperty = Reflect.deleteProperty;
  var objectCreate = Object.create, arrayIsArray = Array.isArray;
  var floor = Math.floor;
  var parseDecimal = __es.parse_decimal;
  function append(list, value) { defineArrayDataProperty(list, list.length, value); }
  return ({ parse(source, reviver) {
  var text = toString(source), at = 0, depth = 0;
  var scanJSONstring = __es.json_string;
  function fail() { throw new SyntaxError('Invalid JSON at ' + at); }
  function ws() { while (at < text.length && (text[at] === ' ' || text[at] === '\n' || text[at] === '\r' || text[at] === '\t')) at++; }
  function hex(c) { var n = invoke(stringCharCodeAt, c, 0); if (n >= 48 && n <= 57) return n - 48; if (n >= 65 && n <= 70) return n - 55; if (n >= 97 && n <= 102) return n - 87; fail(); }
  function string() {
    if (text[at++] !== '"') fail();
    var result = [];
    while (at < text.length) {
      var c = text[at++];
      if (c === '"') return invoke(arrayJoin, result, '');
      if (invoke(stringCharCodeAt, c, 0) < 32) fail();
      if (c === '\\') {
        c = text[at++];
        if (c === 'u') { var code = 0; for (var j = 0; j < 4; j++) { if (at >= text.length) fail(); code = code * 16 + hex(text[at++]); } c = stringFromCharCode(code); }
        else if (c === 'b') c = '\b'; else if (c === 'f') c = '\f'; else if (c === 'n') c = '\n'; else if (c === 'r') c = '\r'; else if (c === 't') c = '\t';
        else if (c !== '"' && c !== '\\' && c !== '/') fail();
      } append(result, c);
    } fail();
  }
  if (scanJSONstring) {
    string = function () {
      var scanned = scanJSONstring(text, at); at = scanned[1];
      if (scanned[0] === undefined) fail();
      return scanned[0];
    };
  }
  var trackNodes = typeof reviver === 'function', lastNode;
  function value() {
    ws(); if (++depth > 128) throw new RangeError('JSON nesting limit');
    var start = at, c = text[at], result, i;
    var children = trackNodes ? (c === '[' || c === '{' ? invoke(objectCreate, Object, null) : null) : null;
    if (c === '"') result = string();
    else if (c === '{') {
      at++; result = {}; ws();
      if (text[at] !== '}') while (true) {
        ws(); var key = string(); ws(); if (text[at++] !== ':') fail(); var item = value();
        var itemNode = lastNode;
        defineDataProperty(result, key, item);
        if (trackNodes) defineDataProperty(children, key, itemNode);
        ws(); if (text[at] !== ',') break; at++;
      }
      if (text[at++] !== '}') fail();
    } else if (c === '[') {
      at++; result = []; ws();
      if (text[at] !== ']') while (true) {
        var item = value();
        if (trackNodes) defineDataProperty(children, '' + (result.length), lastNode);
        append(result, item); ws(); if (text[at] !== ',') break; at++;
      }
      if (text[at++] !== ']') fail();
    } else if (c === 't') { for (i = 0; i < 4; i++) if (text[at++] !== 'true'[i]) fail(); result = true; }
    else if (c === 'f') { for (i = 0; i < 5; i++) if (text[at++] !== 'false'[i]) fail(); result = false; }
    else if (c === 'n') { for (i = 0; i < 4; i++) if (text[at++] !== 'null'[i]) fail(); result = null; }
    else {
      var start = at;
      if (text[at] === '-') at++;
      if (text[at] === '0') at++;
      else { if (!(text[at] >= '1' && text[at] <= '9')) fail(); while (text[at] >= '0' && text[at] <= '9') at++; }
      if (text[at] === '.') { at++; if (!(text[at] >= '0' && text[at] <= '9')) fail(); while (text[at] >= '0' && text[at] <= '9') at++; }
      if (text[at] === 'e' || text[at] === 'E') { at++; if (text[at] === '+' || text[at] === '-') at++; if (!(text[at] >= '0' && text[at] <= '9')) fail(); while (text[at] >= '0' && text[at] <= '9') at++; }
      if (at - start > 16384) throw new RangeError('JSON number length limit');
      var token = invoke(stringSlice, text, start, at);
      result = token.length <= 15 && invoke(stringIndexOf, token, '.') < 0 && invoke(stringIndexOf, token, 'e') < 0 && invoke(stringIndexOf, token, 'E') < 0
        ? +token : parseDecimal(token);
    }
    depth--;
    if (trackNodes) {
      var primitive = c !== '{' && c !== '[';
      lastNode = {value: result, source: primitive ? invoke(stringSlice, text, start, at) : undefined, children: children};
    }
    return result;
  }
  var result = value(), rootNode = lastNode; ws(); if (at !== text.length) fail();
  if (typeof reviver !== 'function') return result;

  // InternalizeJSONProperty walks children before invoking the reviver on
  // their containing value. Snapshot each object's own enumerable keys and
  // each array's length before descending, while reading each property only
  // when its turn is reached so earlier callbacks can mutate later values.
  function internalize(holder, key, node) {
    var current = holder[key];
    var children = node !== undefined && sameValue(current, node.value) ? node.children : undefined;
    if (current !== null && (typeof current === 'object' || typeof current === 'function')) {
      if (arrayIsArray(current)) {
        var length = +current.length;
        if (length !== length || length <= 0) length = 0;
        else if (length > 9007199254740991) length = 9007199254740991;
        else length = floor(length);
        for (var i = 0; i < length; i++) {
          var index = '' + i;
          var child = children === undefined ? undefined : children[i];
          var replacement = internalize(current, index, child);
          if (replacement === undefined) {
            invoke(deleteProperty, null, current, index);
          } else {
            invoke(defineProperty, null, current, index, {value: replacement, writable: true, enumerable: true, configurable: true});
          }
        }
      } else {
        var keys = invoke(objectKeys, Object, current);
        for (var j = 0; j < keys.length; j++) {
          var property = keys[j];
          var child = children === undefined ? undefined : children[property];
          var replacement = internalize(current, property, child);
          if (replacement === undefined) {
            invoke(deleteProperty, null, current, property);
          } else {
            invoke(defineProperty, null, current, property, {value: replacement, writable: true, enumerable: true, configurable: true});
          }
        }
      }
    }
    var context = {};
    if (node !== undefined && node.source !== undefined && sameValue(current, node.value)) {
      defineDataProperty(context, 'source', node.source);
    }
    return invoke(reviver, holder, key, current, context);
  }
  var root = {'': result};
  function sameValue(left, right) {
    if (left === right) return left !== 0 || 1 / left === 1 / right;
    return left !== left && right !== right;
  }
  return internalize(root, '', rootNode);
  }}).parse;
})();
// Large literals of JSON values evaluate through this parse (docs/large-scripts.md).
__es.json_capture_parse(JSON.parse);
JSON.stringify = (function () {
  var invoke = Function.prototype.call.bind(Function.prototype.call);
  var arrayJoin = Array.prototype.join;
  var stringSlice = String.prototype.slice, arrayIsArray = Array.isArray, objectKeys = Object.keys;
  var objectCreate = Object.create;
  var stringCharCodeAt = String.prototype.charCodeAt;
  var floor = Math.floor;
  var isBoxedString = __es.json_is_boxed_string, isBoxedNumber = __es.json_is_boxed_number;
  var isRawJSONRecord = __es.json_is_raw_json;
  var isBoxedBoolean = __es.json_is_boxed_boolean, isBoxedBigInt = __es.json_is_boxed_bigint;
  var unboxBoolean = __es.json_unbox_boolean, unboxBigInt = __es.json_unbox_bigint;
  var toString = __es.to_string, toNumber = __es.to_number;
  var defineArrayDataProperty = __es.define_array_data_property;
  function append(list, value) { defineArrayDataProperty(list, list.length, value); }
  // Array lengths are already integer uint32 values for ordinary arrays.
  // Proxies can report any value, so take the full LengthOfArrayLike path only
  // when the fast-path invariant does not hold.
  function toLength(length) {
    length = toNumber(length);
    if (length !== length || length <= 0) return 0;
    if (length >= 9007199254740991) return 9007199254740991;
    return floor(length);
  }
  return ({ stringify(value, replacer, space) {
  var stack = [];
  var jsonQuote = __es.json_quote;
  var propertyList = null, gap = '';
  if (typeof replacer === 'function') {
    // The function is applied by encode, after toJSON, for every visited value.
  } else if (replacer !== undefined && replacer !== null && arrayIsArray(replacer)) {
    propertyList = [];
    // Small replacers avoid allocating a map. Once the list grows, a private
    // null-prototype map bounds duplicate checking to one lookup per key.
    var seen = null;
    var replacerLength = replacer.length;
    if (!(typeof replacerLength === 'number' && replacerLength >= 0 && replacerLength <= 4294967295 && replacerLength === (replacerLength >>> 0))) replacerLength = toLength(replacerLength);
    for (var r = 0; r < replacerLength; r++) {
      var candidate = replacer[r], candidateType = typeof candidate;
      if (candidateType === 'string' || candidateType === 'number') candidate = '' + candidate;
      else if (candidate !== null && typeof candidate === 'object') {
        if (isBoxedString(candidate)) candidate = toString(candidate);
        else if (isBoxedNumber(candidate)) candidate = toString(candidate);
        else continue;
      } else continue;
      var duplicate = false;
      if (seen !== null) duplicate = seen[candidate] === true;
      else {
        for (var p = 0; p < propertyList.length; p++) if (propertyList[p] === candidate) { duplicate = true; break; }
        if (!duplicate && propertyList.length >= 32) {
          seen = objectCreate(null);
          for (p = 0; p < propertyList.length; p++) seen[propertyList[p]] = true;
        }
      }
      if (!duplicate) {
        append(propertyList, candidate);
        if (seen !== null) seen[candidate] = true;
      }
    }
  }
  if (typeof space === 'number') {
    var count = space !== space || space <= 0 ? 0 : space >= 10 ? 10 : floor(space);
    while (gap.length < count) gap += ' ';
  } else if (typeof space === 'string') gap = space.length > 10 ? invoke(stringSlice, space, 0, 10) : space;
  else if (space !== undefined && space !== null && typeof space === 'object') {
    if (isBoxedNumber(space)) { var count = toNumber(space); count = count !== count || count <= 0 ? 0 : count >= 10 ? 10 : floor(count); while (gap.length < count) gap += ' '; }
    else if (isBoxedString(space)) { gap = toString(space); if (gap.length > 10) gap = invoke(stringSlice, gap, 0, 10); }
  }
  var indent = '';
  function quote(text) {
    var parts = ['"'], digits = '0123456789abcdef';
    for (var i = 0; i < text.length; i++) {
      var n = invoke(stringCharCodeAt, text, i), c = text[i];
      if (c === '"' || c === '\\') append(parts, '\\' + c);
      else if (n < 32 || (n >= 55296 && n <= 57343)) {
        if (n >= 55296 && n <= 56319 && invoke(stringCharCodeAt, text, i + 1) >= 56320 && invoke(stringCharCodeAt, text, i + 1) <= 57343) { append(parts, c + text[++i]); }
        else append(parts, '\\u' + digits[(n >> 12) & 15] + digits[(n >> 8) & 15] + digits[(n >> 4) & 15] + digits[n & 15]);
      } else append(parts, c);
    } append(parts, '"'); return invoke(arrayJoin, parts, '');
  }
  if (jsonQuote) quote = jsonQuote;
  // The pieces of each array and object are joined, and each wrapper is a
  // template literal: one exact allocation per piece (docs/strings.md).
  function encode(holder, key) {
    var v = holder[key];
    if (v !== null && (typeof v === 'object' || typeof v === 'function' || typeof v === 'bigint')) {
      var toJSON = v.toJSON;
      if (typeof toJSON === 'function') v = invoke(toJSON, v, key);
    }
    if (typeof replacer === 'function') v = invoke(replacer, holder, key, v);
    if (v !== null && typeof v === 'object') {
      // JSON.rawJSON objects serialize as their raw text, unquoted.
      if (isRawJSONRecord(v)) return v.rawJSON;
      if (isBoxedString(v)) v = toString(v);
      else if (isBoxedNumber(v)) v = toNumber(v);
      else if (isBoxedBoolean(v)) v = unboxBoolean(v);
      else if (isBoxedBigInt(v)) v = unboxBigInt(v);
    }
    if (v === null) return 'null';
    var type = typeof v;
    if (type === 'string') return quote(v);
    if (type === 'boolean') return v ? 'true' : 'false';
    if (type === 'number') return v !== v || v === 1 / 0 || v === -1 / 0 ? 'null' : '' + (v === 0 ? 0 : v);
    if (type === 'bigint') throw new TypeError('BigInt JSON');
    if (type !== 'object') return undefined;
    if (stack.length >= 128) throw new RangeError('JSON nesting limit');
    for (var i = 0; i < stack.length; i++) if (stack[i] === v) throw new TypeError('Circular JSON');
    append(stack, v); var result = [], item, stepback = indent;
    indent += gap; var currentIndent = indent;
    if (arrayIsArray(v)) {
      var arrayLength = v.length;
      if (!(typeof arrayLength === 'number' && arrayLength >= 0 && arrayLength <= 4294967295 && arrayLength === (arrayLength >>> 0))) arrayLength = toLength(arrayLength);
      for (i = 0; i < arrayLength; i++) { item = encode(v, '' + i); append(result, item === undefined ? 'null' : item); }
      stack.length--; indent = stepback;
      return result.length && gap ? `[\n${currentIndent}${invoke(arrayJoin, result, ',\n' + currentIndent)}\n${stepback}]` : `[${invoke(arrayJoin, result, ',')}]`;
    }
    var keys = propertyList || objectKeys(v);
    for (i = 0; i < keys.length; i++) { var k = keys[i]; item = encode(v, k); if (item !== undefined) append(result, `${quote(k)}${gap ? ': ' : ':'}${item}`); }
    stack.length--; indent = stepback;
    return result.length && gap ? `{\n${currentIndent}${invoke(arrayJoin, result, ',\n' + currentIndent)}\n${stepback}}` : `{${invoke(arrayJoin, result, ',')}}`;
  }
  var wrapper = { '': value };
  return encode(wrapper, '');
  }}).stringify;
})();

// rawJSON and isRawJSON. The rawJSON objects are branded in Wasm; the parser
// used to validate the text is captured so later changes to JSON.parse do not
// affect it.
(function () {
  var parseJSON = JSON.parse, isRawJSONRecord = __es.json_is_raw_json;
  var markRawJSON = __es.json_raw_json_mark;
  var rawJSON = ({ rawJSON(text) {
    'use strict';
    var jsonString = __es.to_string(text);
    var length = jsonString.length;
    if (length === 0) throw new SyntaxError('Invalid rawJSON text');
    var first = jsonString[0], last = jsonString[length - 1];
    if (first === '\t' || first === '\n' || first === '\r' || first === ' ' ||
        last === '\t' || last === '\n' || last === '\r' || last === ' ') {
      throw new SyntaxError('Invalid rawJSON text');
    }
    var parsed = parseJSON(jsonString);
    if (parsed !== null && typeof parsed === 'object') throw new SyntaxError('Invalid rawJSON text');
    var raw = Object.create(null);
    Object.defineProperty(raw, 'rawJSON', {value: jsonString, writable: false, enumerable: true, configurable: false});
    markRawJSON(raw);
    Object.preventExtensions(raw);
    return raw;
  }}).rawJSON;
  var isRawJSON = ({ isRawJSON(value) {
    'use strict';
    return isRawJSONRecord(value);
  }}).isRawJSON;
  Object.defineProperty(JSON, 'rawJSON', {value: rawJSON, writable: true, enumerable: false, configurable: true});
  Object.defineProperty(JSON, 'isRawJSON', {value: isRawJSON, writable: true, enumerable: false, configurable: true});
}());

// The methods above are non-constructors with spec names; the properties are
// non-enumerable, and JSON carries @@toStringTag.
Object.defineProperty(JSON, 'parse', {enumerable: false});
Object.defineProperty(JSON, 'stringify', {enumerable: false});
Object.defineProperty(JSON, Symbol.toStringTag, {value: 'JSON', writable: false, enumerable: false, configurable: true});
