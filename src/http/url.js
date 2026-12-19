// WHATWG form encoding and an explicitly bounded HTTP(S) URL implementation.
// Parsing and all accessors execute in the guest; no URL host import is used.
function __fsUSV(value) {
  if (typeof value === 'symbol') throw new TypeError('Cannot convert a Symbol to a string');
  var text = typeof value === 'string' ? value : String(value);
  if (__native.usv) return __native.usv(text);
  var parts = null, start = 0;
  for (var i = 0; i < text.length; i++) {
    var c = text.charCodeAt(i);
    if (c >= 55296 && c <= 56319 && text.charCodeAt(i + 1) >= 56320 && text.charCodeAt(i + 1) <= 57343) { i++; continue; }
    if (c >= 55296 && c <= 57343) { if (!parts) parts = []; parts.push(text.slice(start, i)); parts.push('\uFFFD'); start = i + 1; }
  }
  if (!parts) return text;
  parts.push(text.slice(start)); return parts.join('');
}
function __fsHex(c) {
  if (c >= 48 && c <= 57) return c - 48;
  if (c >= 65 && c <= 70) return c - 55;
  if (c >= 97 && c <= 102) return c - 87;
  return -1;
}
function __fsURLDecode(text, plus) {
  if (__native.url_decode) { var decoded = __native.url_decode(text, plus ? 1 : 0); if (decoded === undefined) throw new RangeError('Text encoding limit'); return decoded; }
  // Inputs are already USVStrings; without escapes, UTF-8 roundtripping is redundant.
  if (text.indexOf('%') < 0 && (!plus || text.indexOf('+') < 0)) return text;
  // A leading NUL prevents TextDecoder's BOM stripping; URL decoding preserves it.
  var bytes = __fsEncoder.encode(text), out = new ByteBuffer(bytes.byteLength + 1), n = 1;
  out.set(0, 0);
  for (var i = 0; i < bytes.byteLength; i++) {
    var c = bytes.get(i);
    if (plus && c === 43) c = 32;
    else if (c === 37 && i + 2 < bytes.byteLength) {
      var a = __fsHex(bytes.get(i + 1)), b = __fsHex(bytes.get(i + 2));
      if (a >= 0 && b >= 0) { c = a * 16 + b; i += 2; }
    }
    out.set(n++, c);
  }
  return __fsDecoder.decode(out.slice(0, n)).slice(1);
}
function __fsURLEncode(text, kind) {
  if (__native.url_encode) { var encoded = __native.url_encode(text, kind === 'form' ? 0 : kind === 'fragment' ? 1 : kind === 'query' ? 2 : kind === 'path' ? 3 : 4); if (encoded === undefined) throw new RangeError('Text encoding limit'); return encoded; }
  var extra = kind === 'fragment' ? ' "<>`' : kind === 'query' ? ' "#<>\'' : kind === 'path' ? ' "#<>?^`{}' : ' "#<>?^`{}/:;=@[\\]|';
  // Preserve unchanged ASCII spans without building a byte buffer and a string
  // per byte. The general encoder below handles Unicode and reserved characters.
  var unchanged = true;
  for (var scan=0;scan<text.length;scan++) {
    var code=text.charCodeAt(scan);
    var safeASCII=kind === 'form' ? ((code>=48&&code<=57)||(code>=65&&code<=90)||(code>=97&&code<=122)||code===42||code===45||code===46||code===95)
      : code>32&&code<127&&extra.indexOf(text[scan])<0;
    if(!safeASCII){unchanged=false;break;}
  }
  if(unchanged)return text;
  var parts = [], bytes = __fsEncoder.encode(text), hex = '0123456789ABCDEF';
  for (var i = 0; i < bytes.byteLength; i++) {
    var c = bytes.get(i), ch = String.fromCharCode(c);
    var safe = kind === 'form' ? ((c >= 48 && c <= 57) || (c >= 65 && c <= 90) || (c >= 97 && c <= 122) || '*-._'.indexOf(ch) >= 0)
      : c > 31 && c < 127 && extra.indexOf(ch) < 0;
    parts.push(kind === 'form' && c === 32 ? '+' : safe ? ch : '%' + hex[(c >> 4) & 15] + hex[c & 15]);
  }
  return parts.join('');
}
function __fsParamsParse(text) {
  if (__native.url_query_parse) { var parsed = __native.url_query_parse(text); if (parsed === undefined) throw new RangeError('Text encoding limit'); return parsed; }
  var result = [], start = 0;
  while (start < text.length) {
    var end = text.indexOf('&', start); if (end < 0) end = text.length;
    if (end > start) {
      var at = text.indexOf('=', start); if (at < 0 || at > end) at = end;
      result.push([__fsURLDecode(text.slice(start, at), true), __fsURLDecode(at === end ? '' : text.slice(at + 1, end), true)]);
    }
    start = end + 1;
  }
  return result;
}
function __fsParams(self) {
  if (!(self instanceof URLSearchParams) || !Array.isArray(self._pairs)) throw new TypeError('Invalid URLSearchParams receiver');
  return self._pairs;
}
function __fsParamsUpdate(self) {
  self._text = null;
  if (self._url) { self._url._queryDirty = true; }
}
function __fsQuerySync(self) {
  if (self._queryDirty) {
    var text = __fsParamsText(self._params);
    self._url.query = text.length ? text : null; self._queryDirty = false;
  }
}
function URLSearchParams(init) {
  if (!new.target) throw new TypeError('URLSearchParams requires new');
  this._url = null; this._text = null;
  if (init !== undefined && init !== null && !__es.is_object(init)) {
    var text = __fsUSV(init); this._pairs = __fsParamsParse(text[0] === '?' ? text.slice(1) : text); return;
  }
  this._pairs = [];
  if (init === undefined || init === null) return;
  var self = this;
  if (__es.is_object(init)) {
    var method = init[__es.iterator_symbol];
    if (method !== undefined && method !== null) {
      __es.each(init, function (entry) {
        var pair = []; __es.each(entry, function (value) { pair.push(__fsUSV(value)); });
        if (pair.length !== 2) throw new TypeError('Query pair must have two items');
        self._pairs.push(pair);
      }, method);
    } else {
      var keys = Object.keys(init);
      for (var i = 0; i < keys.length; i++) self._pairs.push([__fsUSV(keys[i]), __fsUSV(init[keys[i]])]);
    }
  }
}
URLSearchParams.prototype.append = function (name, value) {
  __fsParams(this); if (arguments.length < 2) throw new TypeError('append requires two arguments');
  name = __fsUSV(name); value = __fsUSV(value); this._pairs.push([name, value]); __fsParamsUpdate(this);
};
URLSearchParams.prototype.delete = function (name, value) {
  __fsParams(this); if (!arguments.length) throw new TypeError('delete requires a name');
  name = __fsUSV(name); var filtered = value !== undefined; if (filtered) value = __fsUSV(value);
  var pairs = this._pairs, n = 0;
  for (var i = 0; i < pairs.length; i++) if (pairs[i][0] !== name || (filtered && pairs[i][1] !== value)) pairs[n++] = pairs[i];
  pairs.length = n; __fsParamsUpdate(this);
};
URLSearchParams.prototype.get = function (name) {
  __fsParams(this); if (!arguments.length) throw new TypeError('get requires a name'); name = __fsUSV(name); var pairs = this._pairs;
  for (var i = 0; i < pairs.length; i++) if (pairs[i][0] === name) return pairs[i][1]; return null;
};
URLSearchParams.prototype.getAll = function (name) {
  __fsParams(this); if (!arguments.length) throw new TypeError('getAll requires a name'); name = __fsUSV(name); var pairs = this._pairs;
  var out = []; for (var i = 0; i < pairs.length; i++) if (pairs[i][0] === name) out.push(pairs[i][1]); return out;
};
URLSearchParams.prototype.has = function (name, value) {
  __fsParams(this); if (!arguments.length) throw new TypeError('has requires a name'); name = __fsUSV(name);
  var filtered = value !== undefined; if (filtered) value = __fsUSV(value);
  var pairs = this._pairs;
  for (var i = 0; i < pairs.length; i++) if (pairs[i][0] === name && (!filtered || pairs[i][1] === value)) return true; return false;
};
URLSearchParams.prototype.set = function (name, value) {
  __fsParams(this); if (arguments.length < 2) throw new TypeError('set requires two arguments');
  name = __fsUSV(name); value = __fsUSV(value); var pairs = this._pairs, n = 0, found = false;
  for (var i = 0; i < pairs.length; i++) { var p = pairs[i]; if (p[0] !== name) pairs[n++] = p; else if (!found) { p[1] = value; pairs[n++] = p; found = true; } }
  pairs.length = n; if (!found) pairs.push([name, value]); __fsParamsUpdate(this);
};
URLSearchParams.prototype.sort = function () {
  var pairs = __fsParams(this);
  // Stable merge sort by UTF-16 code units, independent of engine Array.sort.
  for (var width = 1; width < pairs.length; width *= 2) {
    var out = [];
    for (var start = 0; start < pairs.length; start += 2 * width) {
      var a = start, ae = Math.min(start + width, pairs.length), b = ae, be = Math.min(start + 2 * width, pairs.length);
      while (a < ae || b < be) { if (b === be || (a < ae && pairs[a][0] <= pairs[b][0])) out.push(pairs[a++]); else out.push(pairs[b++]); }
    }
    pairs = out;
  }
  this._pairs = pairs; __fsParamsUpdate(this);
};
URLSearchParams.prototype.forEach = function (callback, thisArg) {
  __fsParams(this); if (typeof callback !== 'function') throw new TypeError('Callback required');
  for (var i = 0; i < this._pairs.length; i++) { var p = this._pairs[i]; callback.call(thisArg, p[1], p[0], this); }
};
function __fsParamsIterator(self, kind) {
  __fsParams(self); var index = 0;
  return __es.iterator(function () {
    if (index >= self._pairs.length) return { done: true, value: undefined };
    var p = self._pairs[index++]; return { done: false, value: kind === 0 ? p[0] : kind === 1 ? p[1] : [p[0], p[1]] };
  });
}
URLSearchParams.prototype.keys = function () { return __fsParamsIterator(this, 0); };
URLSearchParams.prototype.values = function () { return __fsParamsIterator(this, 1); };
URLSearchParams.prototype.entries = function () { return __fsParamsIterator(this, 2); };
URLSearchParams.prototype[Symbol.iterator] = URLSearchParams.prototype.entries;
function __fsParamsText(self) {
  var pairs = __fsParams(self); if (self._text !== null) return self._text;
  if (__native.url_query_text) { var encoded = __native.url_query_text(pairs); if (encoded !== undefined) { self._text = encoded; return encoded; } }
  var out = [];
  for (var i = 0; i < pairs.length; i++) out.push(__fsURLEncode(pairs[i][0], 'form') + '=' + __fsURLEncode(pairs[i][1], 'form'));
  self._text = out.join('&'); return self._text;
}
URLSearchParams.prototype.toString = function () { return __fsParamsText(this); };
Object.defineProperty(URLSearchParams.prototype, 'size', { get: function () { return __fsParams(this).length; } });

function __fsURLClean(text, trim) {
  var start = 0, end = text.length;
  if (trim) { while (start < end && text.charCodeAt(start) <= 32) start++; while (end > start && text.charCodeAt(end - 1) <= 32) end--; }
  if(text.indexOf('\t')<0&&text.indexOf('\n')<0&&text.indexOf('\r')<0)return start===0&&end===text.length?text:text.slice(start,end);
  var out = []; for (var i = start; i < end; i++) { var c = text.charCodeAt(i); if (c !== 9 && c !== 10 && c !== 13) out.push(text[i]); }
  return out.join('');
}
function __fsIPv4Number(text) {
  if (!text.length) return -1;
  var base = 10, n = 0, at = 0;
  if (text.length >= 2 && text[0] === '0') { if (text[1] === 'x' || text[1] === 'X') { base = 16; at = 2; } else { base = 8; at = 1; } }
  for (; at < text.length; at++) { var d = __fsHex(text.charCodeAt(at)); if (d < 0 || d >= base) return -1; n = Math.min(4294967296, n * base + d); }
  return n;
}
function __fsURLHost(text) {
  if (!text.length) throw new TypeError('Empty URL host');
  if (text[0] === '[') return __fsIPv6Address(text);
  text = __fsLower(__fsURLDecode(text, false));
  if (__native.url_host) {
    var nativeHost = __native.url_host(text);
    if (typeof nativeHost === 'string') return nativeHost;
    if (nativeHost === 2) throw new TypeError('IDNA URL hosts are not supported');
    if (nativeHost === 3) throw new TypeError('Invalid IPv4');
    throw new TypeError('Invalid or unsupported URL host');
  }
  for (var i = 0; i < text.length; i++) { var c = text.charCodeAt(i); if (c <= 32 || c >= 127 || '#%/:<>?@[\\]^|'.indexOf(text[i]) >= 0) throw new TypeError('Invalid or unsupported URL host'); }
  // International domain conversion is a separate capability, not an approximation.
  var labels = text.split('.');
  for (var j = 0; j < labels.length; j++) if (labels[j].slice(0, 4) === 'xn--') throw new TypeError('IDNA URL hosts are not supported');
  var parts = labels; if (parts.length > 1 && parts[parts.length - 1] === '') parts.pop();
  var last = parts[parts.length - 1], numeric = last.length > 0;
  for (var k = 0; k < last.length; k++) if (last.charCodeAt(k) < 48 || last.charCodeAt(k) > 57) numeric = false;
  if (!numeric && __fsIPv4Number(last) < 0) return text;
  if (parts.length > 4) throw new TypeError('Invalid IPv4');
  var address = 0;
  for (var p = 0; p < parts.length; p++) {
    var n = parts[p].length ? __fsIPv4Number(parts[p]) : -1;
    var powers = [1, 256, 65536, 16777216, 4294967296];
    if (n < 0 || (p + 1 < parts.length ? n > 255 : n >= powers[5 - parts.length])) throw new TypeError('Invalid IPv4');
    address += p + 1 < parts.length ? n * powers[3 - p] : n;
  }
  return '' + Math.floor(address / 16777216) + '.' + (Math.floor(address / 65536) % 256) + '.' + (Math.floor(address / 256) % 256) + '.' + (address % 256);
}
function __fsIPv6Address(text) {
  if (text[text.length - 1] !== ']') throw new TypeError('Invalid IPv6');
  var body = text.slice(1, -1), split = body.indexOf('::'), left = [], right = [];
  if (split >= 0) { if (body.indexOf('::', split + 2) >= 0) throw new TypeError('Invalid IPv6'); left = body.slice(0, split).split(':'); right = body.slice(split + 2).split(':'); if (left.length === 1 && left[0] === '') left = []; if (right.length === 1 && right[0] === '') right = []; }
  else left = body.split(':');
  function parse(parts) {
    var out = [];
    for (var i = 0; i < parts.length; i++) {
      var part = parts[i];
      if (part.indexOf('.') >= 0) {
        if (i + 1 !== parts.length) throw new TypeError('Invalid IPv6');
        var bytes = part.split('.'); if (bytes.length !== 4) throw new TypeError('Invalid IPv6');
        var ns = [];
        for (var j = 0; j < 4; j++) { var s = bytes[j], n = 0; if (!s.length || (s.length > 1 && s[0] === '0')) throw new TypeError('Invalid IPv6'); for (var k = 0; k < s.length; k++) { var c = s.charCodeAt(k); if (c < 48 || c > 57) throw new TypeError('Invalid IPv6'); n = n * 10 + c - 48; } if (n > 255) throw new TypeError('Invalid IPv6'); ns.push(n); }
        out.push(ns[0] * 256 + ns[1]); out.push(ns[2] * 256 + ns[3]);
      } else {
        if (!part.length || part.length > 4) throw new TypeError('Invalid IPv6'); var value = 0;
        for (var x = 0; x < part.length; x++) { var digit = __fsHex(part.charCodeAt(x)); if (digit < 0) throw new TypeError('Invalid IPv6'); value = value * 16 + digit; } out.push(value);
      }
    } return out;
  }
  if (split >= 0 && left.join(':').indexOf('.') >= 0) throw new TypeError('Invalid IPv6');
  var a = parse(left), b = parse(right), words = a;
  if (split < 0 ? a.length !== 8 : a.length + b.length >= 8) throw new TypeError('Invalid IPv6');
  if (split >= 0) { var zeros = 8 - a.length - b.length; for (var z = 0; z < zeros; z++) words.push(0); for (var r = 0; r < b.length; r++) words.push(b[r]); }
  var best = -1, bestLength = 1;
  for (var at = 0; at < 8;) { if (words[at] !== 0) { at++; continue; } var end = at; while (end < 8 && words[end] === 0) end++; if (end - at > bestLength) { best = at; bestLength = end - at; } at = end; }
  var hex = '0123456789abcdef', encoded = [];
  for (var wi = 0; wi < 8; wi++) { var v = words[wi], h = ''; do { h = hex[v % 16] + h; v = Math.floor(v / 16); } while (v); encoded.push(h); }
  if (best < 0) return '[' + encoded.join(':') + ']';
  var before = [], after = []; for (var bi = 0; bi < best; bi++) before.push(encoded[bi]); for (var ai = best + bestLength; ai < 8; ai++) after.push(encoded[ai]);
  return '[' + before.join(':') + '::' + after.join(':') + ']';
}
function __fsURLPort(text, protocol) {
  if (text === '') return ''; var n = 0;
  if (__native.url_port) { n = __native.url_port(text); if (n < 0) throw new TypeError('Invalid URL port'); }
  else for (var i = 0; i < text.length; i++) { var c = text.charCodeAt(i); if (c < 48 || c > 57) throw new TypeError('Invalid URL port'); n = n * 10 + c - 48; if (n > 65535) throw new TypeError('Invalid URL port'); }
  return n === (protocol === 'http:' ? 80 : 443) ? '' : '' + n;
}
function __fsURLPath(text) {
  if (__native.url_path) { var path = __native.url_path(text); if (path === undefined) throw new RangeError('Text encoding limit'); return path; }
  if(text.indexOf('\\')>=0){var clean=[];for(var i=0;i<text.length;i++)clean.push(text[i]==='\\'?'/':text[i]);text=clean.join('');}
  var parts = text.split('/'), out = [];
  for (var p = parts[0] === '' ? 1 : 0; p < parts.length; p++) {
    var part = parts[p], dot = part.length <= 6 ? __fsLower(part) : part, last = p + 1 === parts.length;
    if (dot === '.' || dot === '%2e') { if (last) out.push(''); }
    else if (dot === '..' || dot === '.%2e' || dot === '%2e.' || dot === '%2e%2e') { if (out.length) out.pop(); if (last) out.push(''); }
    else out.push(__fsURLEncode(part, 'path'));
  }
  return '/' + out.join('/');
}
function __fsURLParse(text, base) {
  text = __fsURLClean(text, true);
  var u = { protocol: '', username: '', password: '', hostname: '', port: '', pathname: '/', query: null, fragment: null };
  var colon = text.indexOf(':'), scheme = colon > 0;
  if (scheme) for (var s = 0; s < colon; s++) { var c = text.charCodeAt(s); if (!((c >= 65 && c <= 90) || (c >= 97 && c <= 122) || (s > 0 && ((c >= 48 && c <= 57) || '+-.'.indexOf(text[s]) >= 0)))) scheme = false; }
  if (scheme) {
    u.protocol = __fsLower(text.slice(0, colon)) + ':';
    if (u.protocol !== 'http:' && u.protocol !== 'https:') throw new TypeError('Only HTTP(S) URLs are supported');
    text = text.slice(colon + 1);
    if (base && u.protocol === base.protocol && !(text.length >= 2 && (text[0] === '/' || text[0] === '\\') && (text[1] === '/' || text[1] === '\\'))) scheme = false;
  }
  if (!scheme) {
    if (!base) throw new TypeError('Relative URL requires a base');
    u = { protocol: base.protocol, username: base.username, password: base.password, hostname: base.hostname, port: base.port, pathname: base.pathname, query: base.query, fragment: null };
  }
  var authority = scheme || (text.length >= 2 && (text[0] === '/' || text[0] === '\\') && (text[1] === '/' || text[1] === '\\'));
  if (authority) {
    var start = 0; while (text[start] === '/' || text[start] === '\\') start++;
    var end = start;
    if (__native.url_authority_end) end = __native.url_authority_end(text, start);
    else while (end < text.length && '/\\?#'.indexOf(text[end]) < 0) end++;
    var host = text.slice(start, end); text = text.slice(end); u.username = ''; u.password = ''; u.query = null; u.pathname = '/';
    var at = -1;
    if (__native.url_last_at) at = __native.url_last_at(host);
    else for (var h = 0; h < host.length; h++) if (host[h] === '@') at = h;
    if (at >= 0) { var auth = host.slice(0, at), sep = auth.indexOf(':'); u.username = __fsURLEncode(sep < 0 ? auth : auth.slice(0, sep), 'userinfo'); u.password = sep < 0 ? '' : __fsURLEncode(auth.slice(sep + 1), 'userinfo'); host = host.slice(at + 1); }
    var portAt = host[0] === '[' ? host.indexOf(']') + 1 : host.indexOf(':');
    if (host[0] === '[' && portAt === 0) throw new TypeError('Invalid IPv6');
    if (portAt >= 0 && portAt < host.length) { if (host[portAt] !== ':') throw new TypeError('Invalid URL host'); u.port = __fsURLPort(host.slice(portAt + 1), u.protocol); host = host.slice(0, portAt); } else u.port = '';
    u.hostname = __fsURLHost(host);
  }
  var fragment = text.indexOf('#'); if (fragment >= 0) { u.fragment = __fsURLEncode(text.slice(fragment + 1), 'fragment'); text = text.slice(0, fragment); }
  var query = text.indexOf('?'); if (query >= 0) { u.query = __fsURLEncode(text.slice(query + 1), 'query'); text = text.slice(0, query); } else if (text.length || authority) u.query = null;
  if (text.length) {
    if (authority || text[0] === '/' || text[0] === '\\') u.pathname = __fsURLPath(text);
    else { var slash = 0; for (var pi = 0; pi < u.pathname.length; pi++) if (u.pathname[pi] === '/') slash = pi; u.pathname = __fsURLPath(u.pathname.slice(0, slash + 1) + text); }
  }
  return u;
}
function __fsURL(self) { if (!(self instanceof URL) || !self._url) throw new TypeError('Invalid URL receiver'); return self._url; }
function __fsURLSerialize(u) { return u.protocol + '//' + (u.username || u.password ? u.username + (u.password ? ':' + u.password : '') + '@' : '') + u.hostname + (u.port ? ':' + u.port : '') + u.pathname + (u.query !== null ? '?' + u.query : '') + (u.fragment !== null ? '#' + u.fragment : ''); }
function URL(input, base) {
  if (!new.target) throw new TypeError('URL requires new');
  if (!arguments.length) throw new TypeError('URL requires an input');
  input = __fsUSV(input); var parsedBase = base === undefined ? null : __fsURLParse(__fsUSV(base), null);
  this._url = __fsURLParse(input, parsedBase); this._params = null; this._queryDirty = false;
}
URL.prototype.toString = function () { var u = __fsURL(this); __fsQuerySync(this); return __fsURLSerialize(u); };
URL.prototype.toJSON = URL.prototype.toString;
URL.canParse = function (input, base) { if (!arguments.length) throw new TypeError('URL requires an input'); input = __fsUSV(input); if (base !== undefined) base = __fsUSV(base); try { new URL(input, base); return true; } catch (error) { return false; } };
URL.parse = function (input, base) { if (!arguments.length) throw new TypeError('URL requires an input'); input = __fsUSV(input); if (base !== undefined) base = __fsUSV(base); try { return new URL(input, base); } catch (error) { return null; } };
Object.defineProperty(URL.prototype, 'href', { get: URL.prototype.toString, set: function (value) { var u = __fsURLParse(__fsUSV(value), null); __fsURL(this); this._url = u; this._queryDirty = false; if (this._params) { this._params._pairs = __fsParamsParse(u.query === null ? '' : u.query); this._params._text = null; } } });
Object.defineProperty(URL.prototype, 'origin', { get: function () { var u = __fsURL(this); return u.protocol + '//' + u.hostname + (u.port ? ':' + u.port : ''); } });
Object.defineProperty(URL.prototype, 'searchParams', { get: function () { var u = __fsURL(this); if (!this._params) { this._params = new URLSearchParams(u.query === null ? '' : u.query); this._params._url = this; } return this._params; } });
Object.defineProperty(URL.prototype, 'search', { get: function () { __fsURL(this); __fsQuerySync(this); var q = this._url.query; return q ? '?' + q : ''; }, set: function (value) { var text = __fsUSV(value), u = __fsURL(this); u.query = text === '' ? null : __fsURLEncode(__fsURLClean(text[0] === '?' ? text.slice(1) : text, false), 'query'); this._queryDirty = false; if (this._params) { this._params._pairs = __fsParamsParse(u.query === null ? '' : u.query); this._params._text = null; } } });
Object.defineProperty(URL.prototype, 'hash', { get: function () { var h = __fsURL(this).fragment; return h ? '#' + h : ''; }, set: function (value) { var u = __fsURL(this), text = __fsUSV(value); u.fragment = text === '' ? null : __fsURLEncode(__fsURLClean(text[0] === '#' ? text.slice(1) : text, false), 'fragment'); } });
Object.defineProperty(URL.prototype, 'pathname', { get: function () { return __fsURL(this).pathname; }, set: function (value) { __fsURL(this).pathname = __fsURLPath(__fsURLClean(__fsUSV(value), false)); } });
Object.defineProperty(URL.prototype, 'protocol', { get: function () { return __fsURL(this).protocol; }, set: function (value) { var u = __fsURL(this), text = __fsLower(__fsURLClean(__fsUSV(value), false)), at = text.indexOf(':'); text = (at < 0 ? text : text.slice(0, at)) + ':'; if (text === 'http:' || text === 'https:') { u.protocol = text; u.port = __fsURLPort(u.port, text); } } });
function __fsURLHostSetter(self, value, withPort) {
  var u = __fsURL(self), text = __fsURLClean(__fsUSV(value), false), end = 0;
  while (end < text.length && '/\\?#'.indexOf(text[end]) < 0) end++; text = text.slice(0, end);
  var at = text[0] === '[' ? text.indexOf(']') + 1 : text.indexOf(':'), hostname = text, port = u.port;
  if (at >= 0 && at < text.length) { if (!withPort || text[at] !== ':') return; hostname = text.slice(0, at); var p = text.slice(at + 1), n = 0; while (n < p.length && p.charCodeAt(n) >= 48 && p.charCodeAt(n) <= 57) n++; if (n) { try { port = __fsURLPort(p.slice(0, n), u.protocol); } catch (error) {} } }
  try { hostname = __fsURLHost(hostname); } catch (error) { return; }
  u.hostname = hostname; u.port = port;
}
Object.defineProperty(URL.prototype, 'host', { get: function () { var u = __fsURL(this); return u.hostname + (u.port ? ':' + u.port : ''); }, set: function (value) { __fsURLHostSetter(this, value, true); } });
Object.defineProperty(URL.prototype, 'hostname', { get: function () { return __fsURL(this).hostname; }, set: function (value) { __fsURLHostSetter(this, value, false); } });
Object.defineProperty(URL.prototype, 'port', { get: function () { return __fsURL(this).port; }, set: function (value) { var u = __fsURL(this), text = __fsUSV(value); if (text === '') { u.port = ''; return; } text = __fsURLClean(text, false); var i = 0; while (i < text.length && text.charCodeAt(i) >= 48 && text.charCodeAt(i) <= 57) i++; if (i) { try { u.port = __fsURLPort(text.slice(0, i), u.protocol); } catch (error) {} } } });
Object.defineProperty(URL.prototype, 'username', { get: function () { return __fsURL(this).username; }, set: function (value) { __fsURL(this).username = __fsURLEncode(__fsUSV(value), 'userinfo'); } });
Object.defineProperty(URL.prototype, 'password', { get: function () { return __fsURL(this).password; }, set: function (value) { __fsURL(this).password = __fsURLEncode(__fsUSV(value), 'userinfo'); } });
