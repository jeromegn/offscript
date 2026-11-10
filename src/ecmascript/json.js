// JSON implementation shared by the shared Wasm runtime; no host serialization.
var JSON = {};
JSON.parse = (function () {
  var parseText = __es.json_parse, nodeValue = __es.json_node_value, revive = __es.json_revive;
  return ({ parse(source, reviver) {
  // The runtime parses the text (fs_json_parse, docs/json.md). With a
  // reviver it returns a tree of private compact records, which the
  // runtime's InternalizeJSONProperty walk (fs_json_internalize) uses for
  // the source text of values the reviver has not changed.
  // parseText performs ToString(source) itself, before parsing starts.
  if (typeof reviver !== 'function') return parseText(source, false);
  var rootNode = parseText(source, true);
  return revive({'': nodeValue(rootNode)}, rootNode, reviver);
  }}).parse;
})();
JSON.stringify = (function () {
  var invoke = __es.invoke;
  var stringSlice = String.prototype.slice, arrayIsArray = Array.isArray;
  var objectCreate = Object.create;
  var floor = Math.floor;
  var isBoxedString = __es.json_is_boxed_string, isBoxedNumber = __es.json_is_boxed_number;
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
  var stringifyPlain = __es.json_stringify, stringifyGeneral = __es.json_stringify_general;
  return ({ stringify(value, replacer, space) {
  var propertyList = null, gap = '';
  if (typeof replacer === 'function') {
    // The runtime applies it, after toJSON, to every visited value.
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
  // Plain data (no replacer function or property list) is written by the
  // runtime (fs_json_stringify, docs/json.md); null means a value on the
  // way needs the general algorithm below, which then starts over.
  if (propertyList === null && typeof replacer !== 'function') {
    var plain = stringifyPlain(value, gap);
    if (plain !== null) return plain;
  }
  // Otherwise the runtime's general algorithm (docs/json.md), which also
  // writes plain subtrees directly when there is no replacer or list.
  return stringifyGeneral({ '': value }, typeof replacer === 'function' ? replacer : undefined,
    propertyList === null ? undefined : propertyList, gap);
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
