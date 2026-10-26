// JSON implementation shared by the shared Wasm runtime; no host serialization.
var JSON = {};
JSON.parse = function (source, reviver) {
  if (reviver !== undefined) throw new TypeError('JSON reviver unsupported');
  var text = '' + source, at = 0, depth = 0;
  function fail() { throw new SyntaxError('Invalid JSON at ' + at); }
  function ws() { while (at < text.length && (text[at] === ' ' || text[at] === '\n' || text[at] === '\r' || text[at] === '\t')) at++; }
  function hex(c) { var n = c.charCodeAt(0); if (n >= 48 && n <= 57) return n - 48; if (n >= 65 && n <= 70) return n - 55; if (n >= 97 && n <= 102) return n - 87; fail(); }
  function string() {
    if (text[at++] !== '"') fail();
    var result = [];
    while (at < text.length) {
      var c = text[at++];
      if (c === '"') return result.join('');
      if (c.charCodeAt(0) < 32) fail();
      if (c === '\\') {
        c = text[at++];
        if (c === 'u') { var code = 0; for (var j = 0; j < 4; j++) { if (at >= text.length) fail(); code = code * 16 + hex(text[at++]); } c = String.fromCharCode(code); }
        else if (c === 'b') c = '\b'; else if (c === 'f') c = '\f'; else if (c === 'n') c = '\n'; else if (c === 'r') c = '\r'; else if (c === 't') c = '\t';
        else if (c !== '"' && c !== '\\' && c !== '/') fail();
      } result.push(c);
    } fail();
  }
  if (__es.json_string) {
    var scanString = __es.json_string;
    string = function () {
      var scanned = scanString(text, at); at = scanned[1];
      if (scanned[0] === undefined) fail();
      return scanned[0];
    };
  }
  function value() {
    ws(); if (++depth > 128) throw new RangeError('JSON nesting limit');
    var c = text[at], result, i;
    if (c === '"') result = string();
    else if (c === '{') {
      at++; result = {}; ws();
      if (text[at] !== '}') while (true) {
        ws(); var key = string(); ws(); if (text[at++] !== ':') fail(); var item = value();
        Object.defineProperty(result, key, { value: item, writable: true, enumerable: true, configurable: true });
        ws(); if (text[at] !== ',') break; at++;
      }
      if (text[at++] !== '}') fail();
    } else if (c === '[') {
      at++; result = []; ws();
      if (text[at] !== ']') while (true) { result.push(value()); ws(); if (text[at] !== ',') break; at++; }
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
      var token = text.slice(start, at);
      result = token.length <= 15 && token.indexOf('.') < 0 && token.indexOf('e') < 0 && token.indexOf('E') < 0
        ? +token : __es.parse_decimal(token);
    }
    depth--; return result;
  }
  var result = value(); ws(); if (at !== text.length) fail(); return result;
};
JSON.stringify = function (value, replacer, space) {
  if (replacer !== undefined || space !== undefined) throw new TypeError('JSON replacer/space unsupported');
  var stack = [];
  function quote(text) {
    var parts = ['"'], digits = '0123456789abcdef';
    for (var i = 0; i < text.length; i++) {
      var n = text.charCodeAt(i), c = text[i];
      if (c === '"' || c === '\\') parts.push('\\' + c);
      else if (n < 32 || (n >= 55296 && n <= 57343)) {
        if (n >= 55296 && n <= 56319 && text.charCodeAt(i + 1) >= 56320 && text.charCodeAt(i + 1) <= 57343) { parts.push(c + text[++i]); }
        else parts.push('\\u' + digits[(n >> 12) & 15] + digits[(n >> 8) & 15] + digits[(n >> 4) & 15] + digits[n & 15]);
      } else parts.push(c);
    } parts.push('"'); return parts.join('');
  }
  if (__es.json_quote) quote = __es.json_quote;
  function encode(v, key) {
    if (v !== null && typeof v === 'object' && typeof v.toJSON === 'function') v = v.toJSON(key);
    if (v === null) return 'null';
    var type = typeof v;
    if (type === 'string') return quote(v);
    if (type === 'boolean') return v ? 'true' : 'false';
    if (type === 'number') return v !== v || v === 1 / 0 || v === -1 / 0 ? 'null' : '' + (v === 0 ? 0 : v);
    if (type === 'bigint') throw new TypeError('BigInt JSON');
    if (type !== 'object') return undefined;
    if (stack.length >= 128) throw new RangeError('JSON nesting limit');
    for (var i = 0; i < stack.length; i++) if (stack[i] === v) throw new TypeError('Circular JSON');
    stack.push(v); var result = [], item;
    if (Array.isArray(v)) {
      for (i = 0; i < v.length; i++) { item = encode(v[i], '' + i); result.push(item === undefined ? 'null' : item); }
      stack.pop(); return '[' + result.join(',') + ']';
    }
    var keys = Object.keys(v);
    for (i = 0; i < keys.length; i++) { var k = keys[i]; item = encode(v[k], k); if (item !== undefined) result.push(quote(k) + ':' + item); }
    stack.pop(); return '{' + result.join(',') + '}';
  }
  return encode(value, '');
};
