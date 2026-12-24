// The request a job belongs to; the native microtask queue records it with
// each job and restores it before running the job (async_lower::install).
var __fsOwner = 0;
// Small numeric keys have cached decimal strings. Keep these in the normal
// dictionary. A server with increasing IDs quickly leaves that range, and
// most requests open and close in one event, so reserve one slot for them.
// Any overlaps can outlive the first request. Drain them before reusing the
// slot so a repeated ID updates the same entry in the dictionary.
var __fsFirstRequest = { id: 0, request: null, others: 0 };
function __fsKeepRequest(id, request) {
  if (id < 256) { __fsRequests[id] = request; return; }
  var slot = __fsFirstRequest;
  if (slot.request ? slot.id === id : !slot.others) {
    slot.id = id;
    slot.request = request;
  } else {
    if (!__fsRequests[id]) slot.others++;
    __fsRequests[id] = request;
  }
}
function __fsActiveRequest(id) {
  var slot = __fsFirstRequest;
  return slot.request && slot.id === id ? slot.request : __fsRequests[id];
}
function __fsForgetRequest(id) {
  if (id < 256) { delete __fsRequests[id]; return; }
  var slot = __fsFirstRequest;
  if (slot.request && slot.id === id) { slot.request = null; slot.id = 0; }
  else if (__fsRequests[id]) { delete __fsRequests[id]; slot.others--; }
}
function __fsLower(text) {
  if (__native.ascii_lower) return __native.ascii_lower(text);
  var parts=[],start=0;
  for(var i=0;i<text.length;i++){var c=text.charCodeAt(i);if(c>=65&&c<=90){parts.push(text.slice(start,i));parts.push(String.fromCharCode(c+32));start=i+1;}}
  if(!parts.length)return text;parts.push(text.slice(start));return parts.join('');
}
function __fsHeaderName(name) {
  name = __fsLower('' + name); if (!name.length) throw new TypeError('Empty header name');
  var extra = "!#$%&'*+-.^_`|~";
  for (var i = 0; i < name.length; i++) { var c = name.charCodeAt(i); if (!((c >= 97 && c <= 122) || (c >= 48 && c <= 57) || extra.indexOf(name[i]) >= 0)) throw new TypeError('Invalid header name'); }
  return name;
}
function __fsHeaderValue(value) {
  value = '' + value;
  for (var i = 0; i < value.length; i++) { var c = value.charCodeAt(i); if (c === 0 || c === 10 || c === 13 || c > 255) throw new TypeError('Invalid header value'); }
  var start = 0, end = value.length;
  while (start < end && (value[start] === ' ' || value[start] === '\t')) start++;
  while (end > start && (value[end - 1] === ' ' || value[end - 1] === '\t')) end--;
  if (start === 0 && end === value.length) return value;
  return value.slice(start, end);
}
// Choose the Wasm primitives once; coercion and user-visible errors stay in JS.
if (__native.header_name) {
  var __fsNativeHeaderName = __native.header_name;
  __fsHeaderName = function (name) {
    var result = __fsNativeHeaderName(typeof name === 'string' ? name : '' + name);
    if (result === undefined) throw new TypeError('Invalid header name');
    if (!result.length) throw new TypeError('Empty header name');
    return result;
  };
}
if (__native.header_value) {
  var __fsNativeHeaderValue = __native.header_value;
  __fsHeaderValue = function (value) {
    var result = __fsNativeHeaderValue(typeof value === 'string' ? value : '' + value);
    if (result === undefined) throw new TypeError('Invalid header value');
    return result;
  };
}
// _list holds normalized names and values alternately ([name0, value0,
// name1, ...]): one array per Headers instead of one more per pair, and the
// layout the transport reads and writes directly.
function Headers(init) {
  // Another Headers' entries are already normalized; copy them as they are.
  if (init instanceof Headers) { this._list = init._list.slice(); return; }
  this._list = [];
  if (Array.isArray(init)) for (var i = 0; i < init.length; i++) { if (init[i].length !== 2) throw new TypeError('Header pair'); this.append(init[i][0], init[i][1]); }
  else if (init !== undefined && init !== null && typeof Symbol === 'function' && typeof init[Symbol.iterator] === 'function') {
    for (var pair of init) { if (!pair || pair.length !== 2) throw new TypeError('Header pair'); this.append(pair[0], pair[1]); }
  }
  else if (init !== undefined && init !== null) { var keys = Object.keys(init); for (var j = 0; j < keys.length; j++) this.append(keys[j], init[keys[j]]); }
}
// Transport metadata is freshly owned, never shared with another Headers.
// It still goes through normalization (including trimming), without repeating
// public constructor coercion or copying the list.
function __fsIncomingHeaders(list) {
  var headers = Object.create(Headers.prototype);
  for (var i = 0; i < list.length; i += 2) {
    list[i] = __fsHeaderName(list[i]); list[i + 1] = __fsHeaderValue(list[i + 1]);
  }
  headers._list = list; return headers;
}
function __fsHeadersAdd(list, name, value) { list.push(name); list.push(value); }
// The combined value of a normalized name, or null.
function __fsHeadersFind(list, name) { var value = null; for (var i = 0; i < list.length; i += 2) if (list[i] === name) value = value === null ? list[i + 1] : value + ', ' + list[i + 1]; return value; }
Headers.prototype.append = function (name, value) { __fsHeadersAdd(this._list, __fsHeaderName(name), __fsHeaderValue(value)); };
Headers.prototype.get = function (name) { return __fsHeadersFind(this._list, __fsHeaderName(name)); };
Headers.prototype.has = function (name) { return this.get(name) !== null; };
// Lists are never shared between Headers objects, so removal compacts in place.
function __fsRemovePairs(list, name) { var n = 0; for (var i = 0; i < list.length; i += 2) { if (list[i] !== name) { if (n !== i) { list[n] = list[i]; list[n + 1] = list[i + 1]; } n += 2; } } if (n !== list.length) list.length = n; }
Headers.prototype.delete = function (name) { __fsRemovePairs(this._list, __fsHeaderName(name)); };
Headers.prototype.set = function (name, value) { name = __fsHeaderName(name); value = __fsHeaderValue(value); __fsRemovePairs(this._list, name); __fsHeadersAdd(this._list, name, value); };
Headers.prototype.forEach = function (fn) { var seen = {}; for (var i = 0; i < this._list.length; i += 2) { var key = this._list[i]; if (!seen['$' + key]) { seen['$' + key] = true; fn(this.get(key), key, this); } } };
Headers.prototype.getSetCookie = function () { var out = []; for (var i = 0; i < this._list.length; i += 2) if (this._list[i] === 'set-cookie') out.push(this._list[i + 1]); return out; };
function __fsHeaderEntries(h) {
  var names = [], seen = {}, list = h._list, i;
  for (i = 0; i < list.length; i += 2) { var k = list[i]; if (k === 'set-cookie' || !seen['$' + k]) { seen['$' + k] = true; names.push(k); } }
  names.sort();
  var out = [], cookieAt = 0;
  for (i = 0; i < names.length; i++) {
    var name = names[i];
    if (name === 'set-cookie') { while (cookieAt < list.length && list[cookieAt] !== 'set-cookie') cookieAt += 2; out.push([name, list[cookieAt + 1]]); cookieAt += 2; }
    else out.push([name, h.get(name)]);
  }
  return out;
}
Headers.prototype.entries = function () { return __fsHeaderEntries(this)[Symbol.iterator](); };
Headers.prototype.keys = function () { var e = __fsHeaderEntries(this), k = []; for (var i = 0; i < e.length; i++) k.push(e[i][0]); return k[Symbol.iterator](); };
Headers.prototype.values = function () { var e = __fsHeaderEntries(this), v = []; for (var i = 0; i < e.length; i++) v.push(e[i][1]); return v[Symbol.iterator](); };
if (typeof Symbol === 'function' && Symbol.iterator) Headers.prototype[Symbol.iterator] = Headers.prototype.entries;
function AbortSignal() { this._aborted = false; this._reason = undefined; this._listeners = []; this._algorithms = []; this.onabort = null; }
Object.defineProperty(AbortSignal.prototype, 'aborted', { get: function () { return this._aborted; } });
Object.defineProperty(AbortSignal.prototype, 'reason', { get: function () { return this._reason; } });
AbortSignal.prototype.addEventListener = function (type, fn, options) {
  if (type !== 'abort' || fn === null || fn === undefined) return;
  for (var i = 0; i < this._listeners.length; i++) if (this._listeners[i].callback === fn) return;
  this._listeners.push({callback: fn, once: !!(options && options.once)});
};
AbortSignal.prototype.removeEventListener = function (type, fn) { if (type !== 'abort') return; var next = []; for (var i = 0; i < this._listeners.length; i++) if (this._listeners[i].callback !== fn) next.push(this._listeners[i]); this._listeners = next; };
AbortSignal.prototype.throwIfAborted = function () { if (this.aborted) throw this.reason; };
function AbortController() { this.signal = new AbortSignal(); }
// The HTTP scheduler owns timeouts and request cancellation. Streams use
// native abort records. Materialize one only when a pipe subscribes to an
// HTTP signal, so repeated pipes share it and unsubscribe normally.
var __fsStreamAbort = __es.streams_abort;
if (__fsStreamAbort) {
  __es.streams_abort = function (op, signal, argument) {
    if (op >= 2 && op <= 4 && signal instanceof AbortSignal) {
      if (!signal._streamSignal) {
        signal._streamSignal = __fsStreamAbort(0);
        if (signal.aborted) __fsStreamAbort(1, signal._streamSignal, signal.reason);
      }
      signal = signal._streamSignal;
    }
    return __fsStreamAbort(op, signal, argument);
  };
}
function __fsAbortEvent(s) {
  if (s._streamSignal) __fsStreamAbort(1, s._streamSignal, s.reason);
  var listeners = s._listeners.slice(), event = {type:'abort', target:s, currentTarget:s};
  for (var i = 0; i < listeners.length; i++) {
    var listener = listeners[i]; if (s._listeners.indexOf(listener) < 0) continue;
    if (listener.once) s.removeEventListener('abort',listener.callback);
    try { if (typeof listener.callback === 'function') listener.callback.call(s,event); else if (listener.callback && typeof listener.callback.handleEvent === 'function') listener.callback.handleEvent(event); } catch (error) {}
  }
  if (typeof s.onabort === 'function') { try { s.onabort.call(s,event); } catch (error) {} }
}
AbortController.prototype.abort = function (reason) {
  var s = this.signal; if (s.aborted) return;
  reason = reason === undefined ? new DOMException('The operation was aborted', 'AbortError') : reason;
  s._aborted = true; s._reason = reason;
  var dependents = s._algorithms.slice(); s._algorithms = [];
  // Mark every dependent before dispatching any abort event. Source listeners
  // see the final state, and source events precede dependent events (DOM).
  var pending = [];
  for (var a=0;a<dependents.length;a++) {
    var dependent=dependents[a];
    if (!dependent.aborted) { dependent._aborted=true;dependent._reason=reason;pending.push(dependent);if(dependent._cleanup)dependent._cleanup(); }
  }
  if(s._cleanup)s._cleanup();
  __fsAbortEvent(s);
  for(var n=0;n<pending.length;n++)__fsAbortEvent(pending[n]);
};
// _owned: the queued chunks are fresh transport views no other object aliases.
function __fsBody(id, initial, done) { this._id = id; this._owner = __fsOwner; this._queue = []; if (initial && initial.byteLength) this._queue.push(initial); this._done = done; this._error = null; this._errored = false; this._cleanup = null; this._waiting = null; this._disturbed = false; this.locked = false; this._owned = false; }
__fsBody.prototype.getReader = function (options) {
  if (options !== undefined) throw new TypeError('Reader options unsupported');
  if (this.locked) throw new TypeError('Body locked'); this.locked = true; var self = this, released = false;
  return {
    read: function () { return released ? Promise.reject(new TypeError('Reader released')) : self._read(); },
    cancel: function (reason) { return released ? Promise.reject(new TypeError('Reader released')) : self.cancel(reason); },
    releaseLock: function () { if (self._waiting) throw new TypeError('Read pending'); if (!released) { self.locked = false; released = true; } }
  };
};
function __fsTakeChunk(body) {
  var chunk = body._queue[0];
  if (chunk.byteLength > 65536) { body._queue[0] = chunk.slice(65536); return chunk.slice(0, 65536); }
  body._queue.shift(); return chunk;
}
__fsBody.prototype._read = function () {
  var self = this; self._disturbed = true;
  if (self._errored) return Promise.reject(self._error);
  if (self._queue.length) return Promise.resolve({ value: __fsTakeChunk(self), done: false });
  if (self._done) return Promise.resolve({ value: undefined, done: true });
  if (self._waiting) return Promise.reject(new TypeError('Concurrent body read'));
  return new Promise(function (resolve, reject) {
    self._waiting = [resolve, reject];
    if (self._source) __fsPullStream(self); else __fsEmit(3, self._id, 0, null, null);
  });
};
function __fsBodyCleanup(body) { if (body._cleanup) { var cleanup = body._cleanup; body._cleanup = null; cleanup(); } }
__fsBody.prototype.cancel = function (reason) {
  __fsBodyCleanup(this); this._disturbed = true; this._done = true; this._queue = [];
  if (this._waiting) { this._waiting[0]({ done: true }); this._waiting = null; }
  if (this._id) { __fsEmit(4, this._id, 0, null, null); delete __fsBodies[this._id]; }
  var source = this._source;
  if (!source) return Promise.resolve();
  this._source = null;
  return source.cancel(reason);
};
// Keep packet-backed bodies on the single-pull transport path. Only a body
// constructed from a Web Stream needs an upstream reader. Backpressure from
// the host limits delivery to one pending read and one (possibly split) chunk.
function __fsStreamBody(stream) {
  var body = new __fsBody(0, null, false);
  body._source = stream.getReader();
  return body;
}
function __fsPullStream(body) {
  var reader = body._source;
  // Consuming a body leaves its stream locked. Drop our reader reference,
  // without releasing the lock and rejecting reader.closed with a TypeError.
  function fail(error) {
    if (!body._waiting) return;
    body._errored = true; body._error = error;
    var waiting = body._waiting; body._waiting = null;
    body._source = null; waiting[1](error);
  }
  reader.read().then(function (chunk) {
    if (!body._waiting) return;
    var waiting = body._waiting;
    if (chunk.done) {
      body._done = true; body._waiting = null; body._source = null; waiting[0]({ done: true }); return;
    }
    var bytes = chunk.value;
    try {
      if (!(bytes instanceof ByteBuffer)) bytes = __fsFromBufferSource(bytes);
      if (bytes === null) throw new TypeError('Body stream must supply bytes');
      if (!bytes.byteLength) { __fsPullStream(body); return; }
      if (bytes.byteLength > 65536) {
        body._queue.push(bytes.slice(65536));
        bytes = bytes.slice(0, 65536);
      }
      body._waiting = null; waiting[0]({ value: bytes, done: false });
    } catch (error) {
      reader.cancel(error).catch(function () {});
      fail(error);
    }
  }, fail);
}
// Piping and teeing use the same Web Streams machinery as scripts. Avoid
// eager reads and do not materialize a stream just to read a buffered body.
function __fsAsStream(body) {
  var reader = body.getReader();
  return new ReadableStream({
    pull: function (controller) {
      return reader.read().then(function (chunk) {
        if (chunk.done) { reader.releaseLock(); controller.close(); return; }
        var b = chunk.value;
        controller.enqueue(new Uint8Array(__native.bytes_to_buffer(b._data, b._offset, b.byteLength)));
      }, function (error) { reader.releaseLock(); throw error; });
    },
    cancel: function (reason) {
      var cancelled = reader.cancel(reason);
      reader.releaseLock();
      return cancelled;
    }
  }, { highWaterMark: 0 });
}
__fsBody.prototype.pipeTo = function (destination, options) {
  if (this.locked || destination.locked) return Promise.reject(new TypeError('Stream locked'));
  return __fsAsStream(this).pipeTo(destination, options);
};
__fsBody.prototype.pipeThrough = function (transform, options) {
  if (transform.writable.locked) throw new TypeError('Stream locked');
  return __fsAsStream(this).pipeThrough(transform, options);
};
__fsBody.prototype.tee = function () { return __fsAsStream(this).tee(); };
__fsBody.prototype.values = function (options) {
  var reader = this.getReader(), preventCancel = !!(options && options.preventCancel), pending;
  function release() { reader.releaseLock(); reader = null; }
  // Serialize overlapping next/return calls just like ReadableStream.values().
  // Drop the last settled promise so the iterator doesn't retain old bytes.
  function enqueue(step) {
    var result = pending ? pending.then(step, step) : step();
    pending = result;
    function clear() { if (pending === result) pending = undefined; }
    result.then(clear, clear);
    return result;
  }
  function next() {
    if (!reader) return Promise.resolve({ done: true });
    return reader.read().then(function (chunk) {
      if (chunk.done) release();
      return chunk;
    }, function (error) { release(); throw error; });
  }
  return {
    next: function () { return enqueue(next); },
    return: function (value) {
      return enqueue(function () {
        var cancelled = reader && !preventCancel ? reader.cancel(value) : Promise.resolve();
        if (reader) release();
        return cancelled.then(function () { return { value: value, done: true }; });
      });
    },
    [Symbol.asyncIterator]: function () { return this; }
  };
};
__fsBody.prototype[Symbol.asyncIterator] = __fsBody.prototype.values;
// The chunks of a body a reader would deliver in full right now, consumed
// with the same final state (locked, disturbed, empty); undefined otherwise.
function __fsTakeBuffered(object) {
  var body = object.body;
  if (!(body instanceof __fsBody) || body._disturbed || body.locked || !body._done || body._errored || body._source !== undefined) return undefined;
  var queue = body._queue, length = 0;
  for (var i = 0; i < queue.length; i++) length += queue[i].byteLength;
  if (length > 16777216) return undefined;
  body.locked = true; body._disturbed = true; body._queue = [];
  return queue;
}
function __fsConsume(object) {
  if (object.bodyUsed || object.body.locked) return Promise.reject(new TypeError('Body already consumed'));
  var reader = object.body.getReader(), parts = [], length = 0;
  function next() { return reader.read().then(function (chunk) { if (chunk.done) return ByteBuffer.concat(parts); length += chunk.value.byteLength; if (length > 16777216) { reader.cancel(); throw new RangeError('Buffered body limit'); } parts.push(chunk.value); return next(); }); }
  return next();
}
function Request(url, init) {
  init = init || {}; this.url = '' + url; this.method = init.method || 'GET'; this.headers = new Headers(init.headers); this.signal = init.signal || new AbortSignal();
  this.body = __fsMakeBody(init.body, this.headers);
}
// An incoming request normalizes its headers and creates its signal only when
// first read; most handlers read neither. A cancellation before then is kept.
// Initialize the ordinary own fields together, retaining Object.create's
// prototype choice and the usual setter checks. The last parameter is omitted.
var __fsInitRequest = Function.prototype.call.bind(function (url, method, headers, body, empty) {
  'use strict';
  this.url = url; this.method = method; this._rawHeaders = headers; this._headers = empty;
  this._lazySignal = true; this._signal = empty; this._cancelled = empty; this.body = body;
  return this;
});
function __fsIncomingRequest(url, method, headers, body) {
  return __fsInitRequest(Object.create(Request.prototype), url, method, headers, body);
}
Object.defineProperty(Request.prototype, 'headers', { configurable: true,
  get: function () { if (this._rawHeaders !== undefined) { var raw = this._rawHeaders; this._rawHeaders = undefined; this._headers = __fsIncomingHeaders(raw); } return this._headers; },
  set: function (value) { this._rawHeaders = undefined; this._headers = value; } });
Object.defineProperty(Request.prototype, 'signal', { configurable: true,
  get: function () { if (this._lazySignal === true) { this._lazySignal = false; var signal = new AbortSignal(); if (this._cancelled !== undefined) { signal._aborted = true; signal._reason = this._cancelled; } this._signal = signal; } return this._signal; },
  set: function (value) { this._lazySignal = false; this._signal = value; } });
function __fsIncomingResponse(status, headers, body) {
  var response = Object.create(Response.prototype);
  response.status = status; response.ok = status >= 200 && status < 300;
  response.headers = __fsIncomingHeaders(headers); response.body = body; return response;
}
function __fsMakeBody(value, headers) {
  if (value instanceof __fsBody) return value;
  if (value === undefined || value === null) return new __fsBody(0, null, true);
  if (!(value instanceof ByteBuffer)) {
    var fromBuf = typeof __fsFromBufferSource === 'function' ? __fsFromBufferSource(value) : null;
    if (fromBuf !== null) value = fromBuf;
    else {
      if (typeof value === 'object') {
        if (typeof ReadableStream !== 'undefined' && value instanceof ReadableStream) return __fsStreamBody(value);
        if (__native.form_encode && value instanceof FormData) value = __native.form_encode(value);
        if (__native.form_encode && value instanceof Blob) {
          if (value.type && !headers.has('content-type')) headers.set('content-type', value.type);
          return __fsStreamBody(value.stream());
        }
        if (value instanceof URLSearchParams && !headers.has('content-type')) {
          headers.set('content-type', 'application/x-www-form-urlencoded;charset=UTF-8');
        }
      }
      value = __fsEncoder.encode('' + value);
    }
  }
  return new __fsBody(0, value, true);
}
// A finished buffered body resolves directly instead of through a reader.
// Only transport-owned single chunks are returned without a copy.
function __fsBytes() {
  var queue = __fsTakeBuffered(this);
  if (queue === undefined) return __fsConsume(this);
  return Promise.resolve(queue.length === 1 && this.body._owned ? queue[0] : ByteBuffer.concat(queue));
}
var __fsDefaultBytes = __fsBytes;
function __fsArrayBuffer() {
  var queue = this.bytes === __fsDefaultBytes ? __fsTakeBuffered(this) : undefined;
  if (queue === undefined) return __fsConsume(this).then(function (b) { return __native.bytes_to_buffer(b._data, b._offset, b.byteLength); });
  var b = queue.length === 1 ? queue[0] : ByteBuffer.concat(queue);
  return Promise.resolve(__native.bytes_to_buffer(b._data, b._offset, b.byteLength));
}
function __fsBufferedText(queue) { return __fsDecoder.decode(queue.length === 1 ? queue[0] : ByteBuffer.concat(queue)); }
function __fsText() {
  var queue = this.bytes === __fsDefaultBytes ? __fsTakeBuffered(this) : undefined;
  if (queue === undefined) return this.bytes().then(function (b) { return __fsDecoder.decode(b); });
  return Promise.resolve(__fsBufferedText(queue));
}
function __fsJson() {
  var queue = this.text === __fsText && this.bytes === __fsDefaultBytes ? __fsTakeBuffered(this) : undefined;
  if (queue === undefined) return this.text().then(function (text) { return JSON.parse(text); });
  try { return Promise.resolve(JSON.parse(__fsBufferedText(queue))); } catch (e) { return Promise.reject(e); }
}
function __fsBlob() {
  var type = this.headers.get('content-type') || '';
  return this.arrayBuffer().then(function (buffer) { return new Blob([buffer], { type: type }); });
}
function __fsFormData() {
  var type = this.headers.get('content-type') || '';
  return this.arrayBuffer().then(function (buffer) {
    return __native.form_parse(new Uint8Array(buffer), type);
  });
}
Request.prototype.blob = Response.prototype.blob = __fsBlob;
Request.prototype.formData = Response.prototype.formData = __fsFormData;
Request.prototype.bytes = __fsBytes;
Request.prototype.arrayBuffer = __fsArrayBuffer;
Request.prototype.text = __fsText;
Request.prototype.json = __fsJson;
var __fsNoInit = {};
function Response(body, init) {
  if (!init) init = __fsNoInit; this.status = init.status === undefined ? 200 : init.status;
  if (this.status < 200 || this.status > 599 || this.status !== Math.floor(this.status)) throw new RangeError('Response status');
  if ((this.status === 204 || this.status === 205 || this.status === 304) && body !== undefined && body !== null) throw new TypeError('Status forbids a response body');
  this.headers = new Headers(init.headers); this.body = __fsMakeBody(body, this.headers); this.ok = this.status >= 200 && this.status < 300;
  if (typeof body === 'string') {
    // The name and value are known to be normalized: look up and append directly.
    var list = this.headers._list;
    if (list.length === 0 || __fsHeadersFind(list, 'content-type') === null) __fsHeadersAdd(list, 'content-type', 'text/plain;charset=UTF-8');
  }
}
Object.defineProperty(Request.prototype, 'bodyUsed', { get: function () { return this.body._disturbed; } });
Object.defineProperty(Response.prototype, 'bodyUsed', { get: function () { return this.body._disturbed; } });
Response.prototype.bytes = Request.prototype.bytes;
Response.prototype.arrayBuffer = __fsArrayBuffer;
Response.prototype.text = Request.prototype.text;
Response.prototype.json = Request.prototype.json;
var __fsVmBufferedResponse, __fsVmFlush;
function __fsVmEnableUint8Bytes() {
  function u8() {
    var queue = this.arrayBuffer === __fsArrayBuffer ? __fsTakeBuffered(this) : undefined;
    if (queue === undefined) return this.arrayBuffer().then(function (ab) { return new Uint8Array(ab); });
    var b = queue.length === 1 ? queue[0] : ByteBuffer.concat(queue);
    return Promise.resolve(new Uint8Array(__native.bytes_to_buffer(b._data, b._offset, b.byteLength)));
  }
  __fsDefaultBytes = Request.prototype.bytes = Response.prototype.bytes = u8;
  __fsVmBufferedResponse = __fsVmSendLocal;
}
// Capture methods before the application or its imports can replace them.
var __fsVmSendLocal = (function () {
  // The VM buffers a complete reply in its 2 MiB egress slot. A single
  // finished local chunk of at most 1 MiB leaves room for framing and
  // metadata. Open the reader and evaluate headers in the usual order.
  // Retain ordinary pulls for streams and overridden reader/slice hooks.
  var eligible = __native.buffer_candidate;
  var bodyProto = __fsBody.prototype, byteProto = ByteBuffer.prototype, objectProto = Object.prototype;
  var open = bodyProto.getReader, read = bodyProto._read, slice = byteProto.slice;
  var call = Function.prototype.call.bind(Function.prototype.call);
  var own = Function.prototype.call.bind(objectProto.hasOwnProperty);
  var descriptor = Object.getOwnPropertyDescriptor, prototype = Object.getPrototypeOf;
  var array = Array.isArray, arrayProto = Array.prototype, shift = arrayProto.shift;
  var globals = globalThis, promise = Promise, resolve = promise.resolve;
  var promiseProto = promise.prototype, then = promiseProto.then;
  var species = Symbol.species, speciesGetter = descriptor(promise, species).get;
  var object = Object, create = object.create, math = Math, floor = math.floor, buffer = ByteBuffer;
  // Probe only data slots. An accessor descriptor can inherit a value getter.
  function field(object, name, writable, configurable) {
    var slot = descriptor(object, name);
    if (slot && own(slot, 'value') && (!writable || slot.writable) &&
        (!configurable || slot.configurable)) return slot.value;
  }
  function original(object, proto, name, method) {
    return prototype(object) === proto && !own(object, name) && field(proto, name) === method;
  }
  function localBody(body) {
    return eligible(body) && prototype(body) === bodyProto && prototype(bodyProto) === objectProto &&
           !own(body, '_source') && !own(bodyProto, '_source') && !own(objectProto, '_source') &&
           field(body, '_id') === 0 && field(body, '_done') === true && field(body, '_errored') === false;
  }
  function snapshot(list) {
    if (!eligible(list) || !array(list) || prototype(arrayProto) !== objectProto) return;
    var length = field(list, 'length');
    if (typeof length !== 'number' || length > 512) return;
    // Native packet encoding reads dense entries. Avoid getters on the
    // source and inherited setters on the private destination.
    var headers = [];
    for (var i = 0; i < length; i++) {
      var text = field(list, i);
      if (typeof text !== 'string' || own(arrayProto, i) || own(objectProto, i)) return;
      headers[i] = text;
    }
    return headers;
  }
  // Each skipped pull would construct two views via ByteBuffer.slice and
  // assimilate a result object through Promise.resolve(...).then(...).
  function standardPull() {
    var spec = descriptor(promise, species);
    return spec && own(spec, 'get') && spec.get === speciesGetter && !own(objectProto, 'then') &&
           field(globals, 'Promise') === promise && field(promise, 'resolve') === resolve &&
           field(promiseProto, 'then') === then && field(promiseProto, 'constructor') === promise &&
           field(globals, 'Math') === math && field(math, 'floor') === floor &&
           field(globals, 'Object') === object && field(object, 'create') === create &&
           ByteBuffer === buffer && field(buffer, 'prototype') === byteProto && prototype(byteProto) === objectProto &&
           !own(byteProto, '_data') && !own(byteProto, '_offset') && !own(byteProto, 'byteLength') &&
           !own(objectProto, '_data') && !own(objectProto, '_offset') && !own(objectProto, 'byteLength');
  }
  function chunk(body, reader, method) {
    if (!localBody(body) || !original(body, bodyProto, '_read', read) ||
        field(body, 'locked') !== true || field(body, '_disturbed', true) !== false ||
        !eligible(reader) || field(reader, 'read') !== method || !standardPull()) return;
    var queue = field(body, '_queue', true);
    if (!eligible(queue) || !array(queue) || field(queue, 'length', true) !== 1 ||
        !original(queue, arrayProto, 'shift', shift)) return;
    var bytes = field(queue, 0, true, true);
    if (!eligible(bytes) || !original(bytes, byteProto, 'slice', slice)) return;
    var length = field(bytes, 'byteLength'), offset = field(bytes, '_offset');
    if (typeof length === 'number' && length === (length | 0) && length > 65536 && length <= 1048576 &&
        typeof offset === 'number' && offset === (offset | 0) && offset >= 0 && field(bytes, '_data') !== undefined) {
      // Empty the same queue a reader would drain, including exposed aliases.
      body._disturbed = true;
      call(shift, queue);
      return bytes;
    }
  }
  return function (id, response, body) {
    var local = eligible && localBody(body) && original(body, bodyProto, 'getReader', open);
    var getReader = body.getReader, reader = call(getReader, body);
    // An inherited _owner setter could expose the reader to application code.
    var method = local && getReader === open && eligible(reader) && !own(objectProto, '_owner') &&
                 field(reader, 'read');
    reader._owner = id; __fsResponses[id] = reader;
    var status = response.status, list = response.headers._list;
    // Headers are fixed now. The first body pull normally follows the end
    // of this event's microtask checkpoint, when user code may have changed
    // the bytes, replaced a reader hook or cancelled the response.
    var headers = typeof method === 'function' && !__fsVmFlush && typeof status === 'number' && snapshot(list);
    if (!headers) { __fsEmitResponse(id, status, list, false, null); return; }
    __fsVmFlush = function () {
      try {
        var bytes = chunk(body, reader, method);
        if (bytes) {
          delete __fsResponses[id]; __fsForgetRequest(id);
          __fsEmitResponse(id, status, headers, true, bytes);
        } else __fsEmitResponse(id, status, headers, false, null);
      } catch (error) { delete __fsResponses[id]; __fsFail(id, error); }
    };
  };
})();
Response.json = function (value, init) { var text = JSON.stringify(value); if (text === undefined) throw new TypeError('Value is not JSON serializable'); var r = new Response(__fsEncoder.encode(text), init); if (!r.headers.has('content-type')) r.headers.set('content-type', 'application/json'); return r; };
function serve(handler) { if (typeof handler !== 'function' || __fsHandler !== null) throw new TypeError('One handler required'); __fsHandler = handler; }
function __fsReady() { return typeof __fsHandler === 'function'; }
// Service Worker style addEventListener('fetch', ...). Fetch listeners share
// serve()'s single handler slot: the first one installs the dispatcher, and
// mixing listeners with serve() is rejected like a second serve() call.
var __fsFetchListeners = [];
var self = globalThis;
function FetchEvent(request) { this.request = request; this._response = undefined; this._state = 0; }
FetchEvent.prototype.type = 'fetch';
FetchEvent.prototype.respondWith = function (response) {
  if (this._state !== 0) throw new DOMException(this._state === 1 ? 'respondWith already called' : 'respondWith called after dispatch', 'InvalidStateError');
  this._state = 1; this._response = response;
};
FetchEvent.prototype.waitUntil = function (promise) { Promise.resolve(promise).then(undefined, function () {}); };
function __fsDispatchFetch(request) {
  var event = new FetchEvent(request), listeners = __fsFetchListeners;
  for (var i = 0; i < listeners.length && event._state === 0; i++) {
    var listener = listeners[i];
    if (typeof listener === 'function') listener.call(self, event); else listener.handleEvent(event);
  }
  if (event._state !== 1) { event._state = 2; throw new TypeError('No fetch listener called respondWith'); }
  return event._response;
}
function addEventListener(type, listener) {
  if (type !== 'fetch' || listener === null || listener === undefined) return;
  if (typeof listener !== 'function' && (typeof listener !== 'object' || typeof listener.handleEvent !== 'function')) throw new TypeError('Listener must be a function or have handleEvent');
  if (__fsHandler !== null && __fsHandler !== __fsDispatchFetch) throw new TypeError('One handler required');
  if (__fsFetchListeners.indexOf(listener) < 0) __fsFetchListeners.push(listener);
  __fsHandler = __fsDispatchFetch;
}
function removeEventListener(type, listener) {
  if (type !== 'fetch') return;
  var index = __fsFetchListeners.indexOf(listener);
  if (index >= 0) __fsFetchListeners.splice(index, 1);
  if (__fsFetchListeners.length === 0 && __fsHandler === __fsDispatchFetch) __fsHandler = null;
}
function __fsBufferedChunk(body) {
  // The emit operation immediately copies into transport-owned storage, so
  // a sole chunk needs no intermediate concatenation or exposed alias.
  var chunks = body._queue;
  return chunks.length === 0 ? null : chunks.length === 1 ? chunks[0] : ByteBuffer.concat(chunks);
}
var __fsEmptyPacketMetadata;
// Packets go out in calls of at most four arguments (see emit_packet), which
// need no argument vector; a body is staged by a call just before.
var __fsEmitPacket = __native.emit_packet, __fsEmitBody = __native.emit_body;
// A response's head (kind 1), without a metadata object.
function __fsEmitResponse(id, status, list, complete, body) {
  if (__fsEmitPacket) {
    if (body) __fsEmitBody(body._data, body._offset, body.byteLength);
    __fsEmitPacket(complete ? 513 : 257, id, status, list);
  } else __fsEmit(1, id, status, { headers: list, complete: complete }, body);
}
// The transport's JSON metadata keeps headers as [name, value] pairs.
function __fsHeaderPairs(list) { var pairs = []; for (var i = 0; i < list.length; i += 2) pairs.push([list[i], list[i + 1]]); return pairs; }
function __fsEmit(kind, id, aux, meta, body) {
  if (__fsEmitPacket) {
    var extra = null, code = kind;
    if (kind === 1 || kind === 2) { extra = meta.headers; code = kind + (meta.complete ? 512 : 256); }
    if (kind === 2) __native.emit_request(meta.url, meta.method);
    if (kind === 6) extra = meta.error;
    if (kind === 9) extra = meta.delay;
    if (body) __fsEmitBody(body._data, body._offset, body.byteLength);
    __fsEmitPacket(code, id, aux, extra);
    return;
  }
  if (meta && (kind === 1 || kind === 2)) meta.headers = __fsHeaderPairs(meta.headers);
  if (!meta && !__fsEmptyPacketMetadata) __fsEmptyPacketMetadata = __fsEncoder.encode('{}');
  var metadata = meta ? __fsEncoder.encode(JSON.stringify(meta)) : __fsEmptyPacketMetadata;
  __native.emit(kind, id, aux, metadata._data, metadata._offset, metadata.byteLength,
    body ? body._data : metadata._data, body ? body._offset : 0, body ? body.byteLength : 0);
}
function fetch(url, init) {
  var request = url instanceof Request ? url : new Request(url, init), owner = __fsOwner;
  if (!owner || !__fsActiveRequest(owner)) return Promise.reject(new Error('fetch requires an active HTTP request'));
  if (request.signal.aborted) return Promise.reject(request.signal.reason);
  if (request.bodyUsed || request.body.locked) return Promise.reject(new TypeError('Body already consumed'));
  var id;
  do { id = __fsNextId; __fsNextId += 2; if (__fsNextId >= 2147483647) __fsNextId = 1; }
  while (__fsPending[id] || __fsBodies[id] || __fsResponses[id]);
  request.body._disturbed = true;
  return new Promise(function (resolve, reject) {
    function cleanup() { request.signal.removeEventListener('abort', abort); }
    __fsPending[id] = [resolve, reject, owner, cleanup];
    function abort() {
      if (__fsPending[id]) { delete __fsPending[id]; reject(request.signal.reason); }
      var body = __fsBodies[id];
      if (body) { body._errored = true; body._error = request.signal.reason; if (body._waiting) { body._waiting[1](body._error); body._waiting = null; } delete __fsBodies[id]; }
      var upload = __fsResponses[id]; delete __fsResponses[id]; if (upload) upload.cancel();
      __fsEmit(4, id, 0, null, null); cleanup();
    }
    request.signal.addEventListener('abort', abort);
    var size = 0, input = request.body;
    for (var i = 0; i < input._queue.length; i++) size += input._queue[i].byteLength;
    var complete = input._done && size <= 65536, bytes = null;
    if (complete) { bytes = __fsBufferedChunk(input); input._queue = []; }
    else { var reader = input.getReader(); reader._owner = owner; __fsResponses[id] = reader; }
    __fsEmit(2, id, owner, { url: request.url, method: request.method, headers: request.headers._list, complete: complete }, bytes);
  });
}
function __fsSendResponse(id, response) {
  if (!(response instanceof Response)) throw new TypeError('Handler must return Response');
  if (response.bodyUsed || response.body.locked) throw new TypeError('Response body consumed');
  var body = response.body; if (body._errored) throw body._error;
  var size = 0; for (var i = 0; i < body._queue.length; i++) size += body._queue[i].byteLength;
  if (body._done && size <= 65536) { var bytes = __fsBufferedChunk(body); body._disturbed = true; body._queue = []; __fsForgetRequest(id); __fsEmitResponse(id, response.status, response.headers._list, true, bytes); }
  else if (__fsVmBufferedResponse && size > 65536 && size <= 1048576) {
    __fsVmBufferedResponse(id, response, body);
  }
  else { var reader = body.getReader(); reader._owner = id; __fsResponses[id] = reader; __fsEmitResponse(id, response.status, response.headers._list, false, null); }
}
function __fsFail(id, error) {
  __fsForgetRequest(id);
  var message = 'Guest error';
  if (error !== null && error !== undefined && typeof error.message === 'string') message = error.message;
  else if (typeof error === 'string' || typeof error === 'number' || typeof error === 'boolean') message = '' + error;
  __fsEmit(6, id, 0, { error: message }, null);
}
function __fsEvent(data) {
  __fsTimerNesting = 0;
  var kind, id, aux, ml, bl;
  // Compact metadata ends with the packet envelope. Legacy JSON frames
  // keep their five separate reads and pair-to-flat header conversion.
  var meta = __native.packet_meta && __native.packet_meta(data);
  if (meta) {
    kind = meta[6]; id = meta[7]; aux = meta[8]; ml = meta[9]; bl = meta[10];
  } else {
    kind = __native.u32(data, 0) & 2147483647; id = __native.u32(data, 4); aux = __native.u32(data, 8);
    ml = __native.u32(data, 12); bl = __native.u32(data, 16);
    var json = JSON.parse(__fsDecoder.decode(__fsView(data, 20, ml))), flat = json.headers;
    if (Array.isArray(flat)) {
      flat = [];
      for (var h = 0; h < json.headers.length; h++) __fsHeadersAdd(flat, json.headers[h][0], json.headers[h][1]);
    }
    meta = [json.url, json.method, flat, json.complete, json.error, json.delay];
  }
  var bytes = bl ? __fsView(data, 20 + ml, bl) : null;
  if (kind === 9) { __fsStartTimers(); }
  else if (kind === 8) { __fsFireTimer(id); }
  else if (kind === 10) { var t = __fsTimers[id]; if (t) { delete __fsTimers[id]; __fsTimerCount--; } }
  else if (kind === 1) {
    __fsOwner = id;
    var input = new __fsBody(id, bytes, !!aux); input._owned = true;
    var request = __fsIncomingRequest(meta[0], meta[1], meta[2], input);
    __fsKeepRequest(id, request); if (!aux) __fsBodies[id] = request.body;
    var direct = null;
    try {
      var result = __fsHandler(request);
      // A Response returned synchronously is sent once the jobs it queued have
      // run, as its resolution reaction would be, without that reaction.
      if (result instanceof Response && result.then === undefined) direct = result;
      else Promise.resolve(result).then(function (response) { try { __fsSendResponse(id, response); } catch (e) { __fsFail(id, e); } }, function (e) { __fsFail(id, e); });
    }
    catch (e) { __fsFail(id, e); }
    if (direct !== null) { __fsDrain(); try { __fsSendResponse(id, direct); } catch (e) { __fsFail(id, e); } }
  } else if (kind === 2) {
    var pending = __fsPending[id]; delete __fsPending[id];
    if (pending) { __fsOwner = pending[2]; var output = new __fsBody(id, bytes, !!meta[3]); output._owned = true; var response = __fsIncomingResponse(aux, meta[2], output); if (!meta[3]) { __fsBodies[id] = response.body; response.body._cleanup = pending[3]; } else pending[3](); pending[0](response); }
  } else if (kind === 3 || kind === 4 || kind === 5) {
    var body = __fsBodies[id];
    if (body) {
      if (kind === 4) { body._done = true; __fsBodyCleanup(body); delete __fsBodies[id]; }
      else if (kind === 5) { body._errored = true; body._error = new Error(meta[4]); __fsBodyCleanup(body); delete __fsBodies[id]; }
      else if (bytes && bytes.byteLength) body._queue.push(bytes);
      var waiting = body._waiting; body._waiting = null;
      if (waiting) { if (body._errored) waiting[1](body._error); else waiting[0](body._queue.length ? { value: body._queue.shift(), done: false } : { done: body._done }); }
    }
    var rejected = __fsPending[id];
    if (kind === 5 && rejected) { delete __fsPending[id]; __fsOwner = rejected[2]; rejected[3](); rejected[1](new Error(meta[4])); }
  } else if (kind === 6) {
    var reader = __fsResponses[id];
    if (reader) { __fsOwner = reader._owner; reader.read().then(function (chunk) { if (chunk.done) { __fsForgetRequest(id); delete __fsResponses[id]; __fsEmit(8, id, 0, null, null); } else __fsEmit(7, id, 0, null, chunk.value); }, function (e) { delete __fsResponses[id]; __fsFail(id, e); }); }
  } else if (kind === 7) {
    // A trapped checkpoint can leave the previous turn unfinished.
    __fsVmFlush = undefined;
    var abandoned = __fsActiveRequest(id); __fsForgetRequest(id);
    if (abandoned) {
      if (abandoned._lazySignal === true) { if (abandoned._cancelled === undefined) abandoned._cancelled = new Error('Request cancelled'); }
      else AbortController.prototype.abort.call({ signal: abandoned.signal }, new Error('Request cancelled'));
    }
    var responseReader = __fsResponses[id]; delete __fsResponses[id]; if (responseReader) responseReader.cancel();
    var uploadIds = Object.keys(__fsResponses);
    for (var u = 0; u < uploadIds.length; u++) { var upload = __fsResponses[uploadIds[u]]; if (upload._owner === id) { delete __fsResponses[uploadIds[u]]; upload.cancel(); } }
    var bodyIds = Object.keys(__fsBodies);
    for (var b = 0; b < bodyIds.length; b++) { var inputBody = __fsBodies[bodyIds[b]]; if (inputBody._owner === id) inputBody.cancel(); }
    var ids = Object.keys(__fsPending);
    for (var i = 0; i < ids.length; i++) { var p = __fsPending[ids[i]]; if (p[2] === id) { delete __fsPending[ids[i]]; p[3](); p[1](new Error('Request cancelled')); __fsEmit(4, +ids[i], 0, null, null); } }
  }
  __fsDrain();
  if (__fsVmFlush) {
    var finish = __fsVmFlush;
    __fsVmFlush = undefined;
    finish();
  }
  __fsTimerNesting = 0;
}
