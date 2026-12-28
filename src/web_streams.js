  let constructors;
  function initialize() {
    if (constructors !== undefined) return constructors;
    const INTERNAL = {}; // Private writable-close queue sentinel.
    let activePipeCount = 0;
    function state(value, kind) {
      const s = stateOp(value, undefined);
      if (s === undefined || (kind !== undefined && s.kind !== kind)) throw new TypeErrorCtor('Incompatible stream receiver');
      return s;
    }
    function bind(value, s) { return stateOp(value, s); }
    function rejected(reason) { const p = newPromise(); rejectPromise(p, reason); return p; }
    function resolved(value) { const p = newPromise(); fulfill(p, value); return p; }
    const RESOLVED_UNDEFINED = resolved(undefined);
    const noop = function () {};
    // PerformPromiseThen never consults mutable Promise.prototype or @@species.
    function react(p, ok, bad) { performThen(p, ok, bad, undefined, undefined, undefined); }
    function chain(p, ok, bad) { const result = newPromise(); performThen(p, ok, bad, result, undefined, undefined); return result; }
    function handled(p) { react(p, undefined, noop); return p; }
    function dictionary(x) {
      if (x === undefined || x === null) return undefined;
      if (!object(x)) throw new TypeErrorCtor('Expected a dictionary');
      return x;
    }
    function member(x, key) { return x === undefined ? undefined : x[key]; }
    function callback(x, key) {
      const f = member(x, key);
      if (f !== undefined && typeof f !== 'function') throw new TypeErrorCtor('Stream callback is not callable');
      return f;
    }
    function invoke(f, self, a, b, n, internal = false) {
      if (f === undefined) return RESOLVED_UNDEFINED;
      try { const value = n === 0 ? call0(f, self) : n === 1 ? call1(f, self, a) : call2(f, self, a, b);
        return value === undefined ? RESOLVED_UNDEFINED : internal && isPromise(value) ? value : promiseResolve(value); }
      catch (e) { return rejected(e); }
    }
    function hwm(value, fallback) {
      if (value === undefined) return fallback;
      const n = +value;
      if (n !== n || n < 0) throw new RangeErrorCtor('Invalid highWaterMark');
      return n;
    }
    function sizeAlgorithm(value) {
      if (value === undefined) return undefined;
      if (typeof value !== 'function') throw new TypeErrorCtor('Invalid size algorithm');
      return value;
    }
    function queue() { return {items: null, sizes: null, head: 0, tail: 0, total: 0, count: 0, unit: 1}; }
    function compactQueue(q) {
      const items = q.items, h = q.head, count = q.count, sizes = q.sizes;
      if (q.tail > 256 && count * 4 <= q.tail) {
        const next = [];
        for (let i = 0; i < count; i++) defineIndex(next, i, items[h + i]);
        q.items = next;
        if (sizes !== null) {
          const nextSizes = [];
          for (let i = 0; i < count; i++) defineIndex(nextSizes, i, sizes[h + i]);
          q.sizes = nextSizes;
        }
      } else {
        for (let i = 0; i < count; i++) {
          defineIndex(items, i, items[h + i]);
          defineIndex(items, h + i, undefined);
        }
        if (sizes !== null) {
          for (let i = 0; i < count; i++) {
            defineIndex(sizes, i, sizes[h + i]);
            defineIndex(sizes, h + i, 0);
          }
        }
      }
      q.head = 0; q.tail = count;
    }
    function push(q, value, size) {
      let items = q.items;
      if (items === null) { items = []; q.items = items; }
      const count = q.count;
      if (count === 0) {
        q.head = 0; q.tail = 1; q.count = 1; q.total = size; q.sizes = null; q.unit = size;
        defineIndex(items, 0, value);
        return;
      }
      const t = q.tail;
      defineIndex(items, t, value);
      let sizes = q.sizes;
      if (sizes === null) {
        if (size !== q.unit) {
          sizes = []; q.sizes = sizes;
          const u = q.unit;
          for (let i = q.head; i < t; i++) defineIndex(sizes, i, u);
          defineIndex(sizes, t, size);
        }
      } else {
        defineIndex(sizes, t, size);
      }
      q.tail = t + 1; q.count = count + 1; q.total += size;
    }
    function peek(q) { return q.items[q.head]; }
    function shift(q) {
      const h = q.head, items = q.items;
      const value = items[h];
      defineIndex(items, h, undefined);
      const sizes = q.sizes;
      const sz = sizes === null ? q.unit : sizes[h];
      if (sizes !== null) defineIndex(sizes, h, 0);
      const count = q.count - 1;
      q.count = count;
      if (count === 0) {
        q.head = 0; q.tail = 0; q.total = 0; q.sizes = null;
        if (items.length > 64) q.items = null;
      } else {
        q.head = h + 1;
        q.total -= sz;
        if (q.total < 0) q.total = 0;
        if (q.head >= 64 && q.head * 2 >= q.tail) compactQueue(q);
      }
      return value;
    }
    function clear(q) { q.items = null; q.sizes = null; q.head = 0; q.tail = 0; q.total = 0; q.count = 0; }
    // Linked-list queue retained for byte-stream queues and BYOB pending descriptors
    // (host_fetch.js reads pending.head.value and fillDescriptor mutates queue.head.size).
    function nodeQueue() { return {head: null, tail: null, total: 0, count: 0}; }
    function pushNode(q, value, size) {
      const node = {value: value, size: size, next: null};
      if (q.tail === null) q.head = node; else q.tail.next = node;
      q.tail = node; q.total += size; q.count++;
    }
    function takeNode(q) {
      const n = q.head; q.head = n.next; q.count--; q.total -= n.size;
      if (q.head === null) q.tail = null;
      if (q.total < 0) q.total = 0;
      return n;
    }
    function shiftNode(q) { return takeNode(q).value; }
    function clearNode(q) { q.head = null; q.tail = null; q.total = 0; q.count = 0; }
    function enqueueSized(c, chunk) {
      const size = c.size === undefined ? 1 : +call1(c.size, undefined, chunk);
      if (size !== size || size < 0 || size === Infinity) throw new RangeErrorCtor('Invalid chunk size');
      push(c.queue, chunk, size);
    }
    function failRead(request, error) {
      if (request.steps !== undefined) request.steps.error(error); else rejectPromise(request.promise, error);
    }
    function finishRead(request, value, done) {
      if (request.steps !== undefined) { if (done) request.steps.close(value); else request.steps.chunk(value); return; }
      const record = {value: value, done: done};
      if (request.internal) fulfill(request.promise, record); else resolvePromise(request.promise, record);
    }
    function clearReadableAlgorithms(c) {
      c.pull = undefined; c.cancel = undefined; c.source = undefined; c.size = undefined;
      c.fetchRelease = undefined; c.onPullOk = undefined; c.onPullErr = undefined;
      if (c.stream.lazyText !== undefined) {
        c.stream.lazyText = undefined; c.stream.vmText = undefined; c.stream.lazyEncode = undefined;
      }
    }
    function readableClose(s) {
      s.status = 'closed';
      const r = s.readerState;
      if (r === undefined) return;
      if (r.closed !== undefined) fulfill(r.closed, undefined);
      else if (r.onClose !== undefined) r.onClose();
      if (r.kind === 'reader') while (r.requests.count) finishRead(shift(r.requests), undefined, true);
    }
    function readableError(s, e) {
      if (s.status !== 'readable') return;
      s.status = 'errored'; s.error = e;
      const c = s.c;
      if (c.bytes) { clearNode(c.queue); invalidateBYOB(c); clearNode(c.pending); } else clear(c.queue);
      clearReadableAlgorithms(c);
      const r = s.readerState;
      if (r !== undefined) {
        if (r.closed !== undefined) { rejectPromise(r.closed, e); handled(r.closed); }
        else if (r.onError !== undefined) r.onError(e);
        while (r.requests.count) failRead(shift(r.requests), e);
      }
    }
    function desired(c) { return c.stream.status === 'errored' ? null : c.stream.status === 'closed' ? 0 : c.hwm - c.queue.total; }
    function canEnqueue(c) { return !c.closeRequested && c.stream.status === 'readable'; }
    function pullIfNeeded(c) {
      if (c.pull === undefined || !canEnqueue(c) || !c.started) return;
      const s = c.stream, r = s.readerState;
      if (!(r !== undefined && r.requests.count > 0) && desired(c) <= 0) return;
      if (c.pulling) { c.pullAgain = true; return; }
      c.pulling = true;
      if (c.onPullOk === undefined) {
        c.onPullOk = function () {
          c.pulling = false;
          if (c.pullAgain) { c.pullAgain = false; pullIfNeeded(c); }
        };
        c.onPullErr = function (e) { readableError(s, e); };
      }
      const p = invoke(c.pull, c.source, c.object, undefined, 1, c.internal);
      react(p, c.onPullOk, c.onPullErr);
    }
    function defaultClose(c) {
      if (!canEnqueue(c)) throw new TypeErrorCtor('Stream cannot close');
      c.closeRequested = true;
      if (c.queue.count === 0) { clearReadableAlgorithms(c); readableClose(c.stream); }
    }
    function defaultEnqueue(c, chunk) {
      const s = c.stream;
      if (c.closeRequested || s.status !== 'readable') throw new TypeErrorCtor('Stream cannot enqueue');
      const r = s.readerState;
      if (r !== undefined && r.requests.count) {
        finishRead(shift(r.requests), chunk, false);
      } else if (c.size === undefined) {
        const q = c.queue;
        let items = q.items;
        if (items === null) { items = []; q.items = items; }
        const t = q.tail;
        defineIndex(items, t, chunk);
        q.tail = t + 1; q.count++; q.total++;
      } else {
        try { enqueueSized(c, chunk); } catch (e) { readableError(s, e); throw e; }
      }
      if (c.pull !== undefined) pullIfNeeded(c);
    }
    function readableCancel(s, reason) {
      s.disturbed = true;
      if (s.status === 'closed') return resolved(undefined);
      if (s.status === 'errored') return rejected(s.error);
      readableClose(s);
      const r = s.readerState;
      if (r !== undefined && r.kind === 'byobReader') {
        while (r.requests.count) finishRead(shift(r.requests), undefined, true);
      }
      const c = s.c;
      if (c.bytes) { clearNode(c.queue); invalidateBYOB(c); clearNode(c.pending); } else clear(c.queue);
      const p = invoke(c.cancel, c.source, reason, undefined, 1, c.internal);
      clearReadableAlgorithms(c);
      return chain(p, noop);
    }
    function setupReader(reader, stream, byob) {
      const s = state(stream, 'readable');
      if (s.reader !== undefined) throw new TypeErrorCtor('Stream is locked');
      if (byob && !s.c.bytes) throw new TypeErrorCtor('Stream is not a byte stream');
      const r = bind(reader, {kind: byob ? 'byobReader' : 'reader', stream: s, requests: queue(), closed: newPromise(), onClose: undefined, onError: undefined});
      s.reader = reader; s.readerState = r;
      if (s.status === 'closed') fulfill(r.closed, undefined);
      else if (s.status === 'errored') { rejectPromise(r.closed, s.error); handled(r.closed); }
      return r;
    }
    function releaseReader(r) {
      const s = r.stream;
      if (s === undefined) return;
      const e = new TypeErrorCtor('Reader lock released');
      if (s.status === 'readable') rejectPromise(r.closed, e);
      else r.closed = rejected(e);
      handled(r.closed);
      if (s.c.bytes) releaseBYOB(s.c);
      while (r.requests.count) failRead(shift(r.requests), e);
      s.reader = undefined; s.readerState = undefined; r.stream = undefined;
      if(s.c.fetchRelease!==undefined)call0(s.c.fetchRelease,undefined);
    }
    function releasePipeReader(r) {
      const s = r.stream;
      if (s === undefined) return;
      if (s.c.bytes) releaseBYOB(s.c);
      if (r.requests.count) {
        const e = new TypeErrorCtor('Reader lock released');
        while (r.requests.count) failRead(shift(r.requests), e);
      }
      s.reader = undefined; s.readerState = undefined; r.stream = undefined;
      r.onClose = undefined; r.onError = undefined;
      if (s.c.fetchRelease !== undefined) call0(s.c.fetchRelease, undefined);
    }
    function readDefault(r, internal = false, steps = undefined) {
      const p = steps === undefined ? newPromise() : undefined, request = {promise: p, internal: internal, steps: steps};
      const s = r.stream;
      if (s === undefined) { failRead(request, new TypeErrorCtor('Reader released')); return p; }
      s.disturbed = true;
      if (s.status === 'closed') { finishRead(request, undefined, true); return p; }
      if (s.status === 'errored') { failRead(request, s.error); return p; }
      const c = s.c;
      if (c.bytes) { pullDefaultBytes(c, r, request); return p; }
      if (c.queue.count) {
        const chunk = shift(c.queue);
        if (c.closeRequested && !c.queue.count) { clearReadableAlgorithms(c); readableClose(s); }
        else pullIfNeeded(c);
        finishRead(request, chunk, false);
      } else { push(r.requests, request, 0); pullIfNeeded(c); }
      return p;
    }
    class ReadableStream {
      constructor(underlyingSource = undefined, strategy = undefined) {
        const st = dictionary(strategy);
        const high = member(st, 'highWaterMark'), size = member(st, 'size');
        if (underlyingSource !== undefined && !object(underlyingSource)) throw new TypeErrorCtor('Source must be an object');
        const source = dictionary(underlyingSource);
        let auto = member(source, 'autoAllocateChunkSize');
        if (auto !== undefined) { auto = +auto; if (auto !== auto || auto < 0 || auto === Infinity || auto >= 18446744073709551616) throw new TypeErrorCtor('Invalid autoAllocateChunkSize'); auto = floor(auto); }
        const cancel = callback(source, 'cancel'), pull = callback(source, 'pull'), start = callback(source, 'start');
        let type = member(source, 'type');
        if (type !== undefined) { type = `${type}`; if (type !== 'bytes') throw new TypeErrorCtor('Invalid source type'); }
        if (type === 'bytes' && size !== undefined) throw new RangeErrorCtor('Byte streams cannot have a size algorithm');
        const sizeFn = type === 'bytes' ? undefined : sizeAlgorithm(size);
        const highWaterMark = hwm(high, type === 'bytes' ? 0 : 1);
        if (type === 'bytes' && auto === 0) throw new TypeErrorCtor('autoAllocateChunkSize must be positive');
        const isBytes = type === 'bytes';
        const s = bind(this, {kind: 'readable', status: 'readable', error: undefined, reader: undefined, readerState: undefined, disturbed: false, c: undefined});
        const controller = create(isBytes ? ReadableByteStreamController.prototype : ReadableStreamDefaultController.prototype);
        const c = bind(controller, {kind: isBytes ? 'byteController' : 'readableController', object: controller, stream: s,
          bytes: isBytes, internal: false, fetchRelease: undefined, queue: isBytes ? nodeQueue() : queue(), pending: isBytes ? nodeQueue() : undefined, byob: null, auto: auto,
          hwm: highWaterMark, size: sizeFn, source: underlyingSource, pull: pull, cancel: cancel,
          started: false, pulling: false, pullAgain: false, closeRequested: false, onPullOk: undefined, onPullErr: undefined});
        s.c = c;
        const result = start === undefined ? undefined : call1(start, underlyingSource, controller);
        if (result === undefined) {
          if (c.pull === undefined || !canEnqueue(c)) c.started = true;
          else react(RESOLVED_UNDEFINED, function () { c.started = true; pullIfNeeded(c); }, undefined);
        } else {
          react(promiseResolve(result), function () { c.started = true; pullIfNeeded(c); }, function (e) { readableError(s, e); });
        }
      }
      get locked() { return state(this, 'readable').reader !== undefined; }
      cancel(reason = undefined) {
        try { const s = state(this, 'readable'); if (s.reader !== undefined) throw new TypeErrorCtor('Stream is locked'); return readableCancel(s, reason); }
        catch (e) { return rejected(e); }
      }
      getReader(options = undefined) {
        state(this, 'readable'); const opts = dictionary(options); let mode = member(opts, 'mode');
        if (mode !== undefined) { mode = `${mode}`; if (mode !== 'byob') throw new TypeErrorCtor('Invalid reader mode'); }
        return mode === 'byob' ? new ReadableStreamBYOBReader(this) : new ReadableStreamDefaultReader(this);
      }
      tee() { return tee(state(this, 'readable'), this); }
      values(options = undefined) {
        state(this, 'readable'); const opts = dictionary(options);
        const preventCancel = !!member(opts, 'preventCancel');
        const reader = new ReadableStreamDefaultReader(this), r = state(reader);
        const it = create(asyncIteratorPrototype);
        bind(it, {kind: 'asyncIterator', reader: r, preventCancel: preventCancel, finished: false, ongoing: undefined});
        return it;
      }
      static from(iterable) { return streamFrom(iterable); }
    }
    class ReadableStreamDefaultReader {
      constructor(stream) { if (arguments.length === 0) throw new TypeErrorCtor('Stream required'); setupReader(this, stream, false); }
      get closed() { try { return state(this, 'reader').closed; } catch (e) { return rejected(e); } }
      cancel(reason = undefined) { try { const r = state(this, 'reader'); if (r.stream === undefined) throw new TypeErrorCtor('Reader released'); return readableCancel(r.stream, reason); } catch (e) { return rejected(e); } }
      read() { try { return readDefault(state(this, 'reader')); } catch (e) { return rejected(e); } }
      releaseLock() { releaseReader(state(this, 'reader')); }
    }
    class ReadableStreamDefaultController {
      constructor() { throw new TypeErrorCtor('Illegal constructor'); }
      get desiredSize() { return desired(state(this, 'readableController')); }
      close() { defaultClose(state(this, 'readableController')); }
      enqueue(chunk = undefined) { defaultEnqueue(state(this, 'readableController'), chunk); }
      error(e = undefined) { readableError(state(this, 'readableController').stream, e); }
    }
    // Byte controller implementation follows below.
    function viewInfo(view) { return bytesOp(0, view); }
    function transferBuffer(buffer) { return bytesOp(2, buffer); }
    function invalidateBYOB(c) {
      if (c.byob !== null) { const b = state(c.byob); b.c = undefined; b.view = null; c.byob = null; }
    }
    function releaseBYOB(c) {
      if (c.pending.count) {
        const first = c.pending.head.value;
        clearNode(c.pending); first.readerType = 'none'; pushNode(c.pending, first, 0);
      }
    }
    function descriptorView(d) { d.buffer = transferBuffer(d.buffer); return new d.C(d.buffer, d.offset, d.C === DataViewCtor ? d.filled : d.filled / d.element); }
    function commitPull(c, d) {
      if (d.readerType === 'none') return;
      const r = c.stream.readerState;
      finishRead(shift(r.requests), descriptorView(d), c.stream.status === 'closed');
    }
    function cloneBytes(buffer, offset, length) { const copy = new Uint8(length); call2(typedSet, copy, new Uint8(buffer, offset, length), 0); return copy; }
    function enqueueBytes(c, buffer, offset, length) { pushNode(c.queue, {buffer: buffer, offset: offset, length: length}, length); }
    function drainByteQueue(c) {
      if (c.queue.total === 0 && c.closeRequested) {
        if (c.pending.count && c.pending.head.value.filled % c.pending.head.value.element !== 0) {
          const e = new TypeErrorCtor('Incomplete element at end of byte stream'); readableError(c.stream, e); throw e;
        }
        clearReadableAlgorithms(c); readableClose(c.stream);
      } else pullIfNeeded(c);
    }
    function fillDescriptor(c, d) {
      const remaining = d.length - d.filled;
      const maxCopy = min(c.queue.total, remaining);
      const maxFilled = d.filled + maxCopy;
      const aligned = maxFilled - maxFilled % d.element;
      const ready = aligned >= d.minimum;
      let toCopy = ready ? aligned - d.filled : maxCopy;
      while (toCopy > 0) {
        const entry = c.queue.head.value, n = min(toCopy, entry.length);
        call2(typedSet, new Uint8(d.buffer, d.offset + d.filled, n), new Uint8(entry.buffer, entry.offset, n), 0);
        d.filled += n; entry.offset += n; entry.length -= n; toCopy -= n;
        c.queue.total -= n; c.queue.head.size -= n;
        if (entry.length === 0) shiftNode(c.queue);
      }
      return ready;
    }
    function processPulls(c) {
      let head = null, tail = null;
      while (c.pending.count && c.queue.total > 0) {
        const d = c.pending.head.value;
        if (d.readerType === 'none') { shiftNode(c.pending); continue; }
        if (!fillDescriptor(c, d)) break;
        const node = takeNode(c.pending); node.next = null; invalidateBYOB(c);
        if (tail === null) head = node; else tail.next = node;
        tail = node;
      }
      return head;
    }
    function commitPulls(c, node) { while (node !== null) { const next = node.next; commitPull(c, node.value); node = next; } }
    function pullDefaultBytes(c, r, request) {
      const p = request.promise;
      if (c.queue.total > 0) {
        const entry = shiftNode(c.queue);
        const chunk = new Uint8(entry.buffer, entry.offset, entry.length);
        drainByteQueue(c); finishRead(request, chunk, false); return;
      }
      if (c.auto !== undefined) {
        let view;
        try { view = new Uint8(c.auto); } catch (e) { failRead(request, e); return; }
        pushNode(c.pending, {buffer: bytesOp(4, view), offset: 0, length: c.auto, bufferByteLength: c.auto, filled: 0, minimum: 1, element: 1, C: Uint8, readerType: 'default'}, 0);
      }
      push(r.requests, request, 0); pullIfNeeded(c);
    }
    function readInto(r, view, options, internal = false, steps = undefined) {
      if (!isView(view)) throw new TypeErrorCtor('Expected an ArrayBufferView');
      const opts = dictionary(options); let minimum = member(opts, 'min');
      minimum = minimum === undefined ? 1 : +minimum;
      if (minimum !== minimum || minimum < 0 || minimum === Infinity || minimum >= 18446744073709551616) throw new TypeErrorCtor('Invalid minimum');
      minimum = floor(minimum);
      const info = viewInfo(view);
      if (info.length === 0 || bytesOp(1, info.buffer) === 0) throw new TypeErrorCtor('Empty or detached view');
      if (minimum === 0) throw new TypeErrorCtor('Minimum must be positive');
      if (minimum > info.length / info.element) throw new RangeErrorCtor('Invalid minimum');
      const s = r.stream;
      if (s === undefined) throw new TypeErrorCtor('Reader released');
      s.disturbed = true;
      const p = steps === undefined ? newPromise() : undefined, request = {promise: p, internal: internal, steps: steps};
      if (s.status === 'errored') { failRead(request, s.error); return p; }
      info.bufferByteLength = bytesOp(1, info.buffer);
      const d = {buffer: transferBuffer(info.buffer), offset: info.offset, length: info.length, bufferByteLength: info.bufferByteLength, filled: 0, minimum: minimum * info.element, element: info.element, C: info.C, readerType: 'byob'};
      const c = s.c;
      if (c.pending.count) { pushNode(c.pending, d, 0); push(r.requests, request, 0); return p; }
      if (s.status === 'closed') { finishRead(request, descriptorView(d), true); return p; }
      if (c.queue.total > 0) {
        if (fillDescriptor(c, d)) { const value = descriptorView(d); drainByteQueue(c); finishRead(request, value, false); return p; }
        if (c.closeRequested) { const e = new TypeErrorCtor('Insufficient bytes at close'); readableError(s, e); failRead(request, e); return p; }
      }
      pushNode(c.pending, d, 0); push(r.requests, request, 0); pullIfNeeded(c); return p;
    }
    function byteClose(c) {
      if (!canEnqueue(c)) throw new TypeErrorCtor('Stream cannot close');
      if (c.queue.total > 0) { c.closeRequested = true; return; }
      if (c.pending.count && c.pending.head.value.filled % c.pending.head.value.element !== 0) {
        const e = new TypeErrorCtor('Incomplete element at close'); readableError(c.stream, e); throw e;
      }
      clearReadableAlgorithms(c); readableClose(c.stream);
    }
    function byteEnqueue(c, chunk) {
      const info = viewInfo(chunk);
      if (info.length === 0 || bytesOp(1, info.buffer) === 0) throw new TypeErrorCtor('Empty or detached chunk');
      if (!canEnqueue(c)) throw new TypeErrorCtor('Stream cannot enqueue');
      const buffer = transferBuffer(info.buffer), s = c.stream;
      if (c.pending.count) {
        const d = c.pending.head.value;
        d.buffer = transferBuffer(d.buffer); invalidateBYOB(c);
        if (d.readerType === 'none') {
          shiftNode(c.pending);
          if (d.filled) { const copy = cloneBytes(d.buffer, d.offset, d.filled); enqueueBytes(c, bytesOp(4, copy), 0, d.filled); }
        }
      }
      const r = s.readerState;
      if (r !== undefined && r.kind === 'reader') {
        while (r.requests.count && c.queue.total > 0) {
          const entry = shiftNode(c.queue); if (c.pending.count) shiftNode(c.pending);
          finishRead(shift(r.requests), new Uint8(entry.buffer, entry.offset, entry.length), false);
        }
        if (r.requests.count) {
          if (c.pending.count) shiftNode(c.pending);
          finishRead(shift(r.requests), new Uint8(buffer, info.offset, info.length), false);
        } else enqueueBytes(c, buffer, info.offset, info.length);
      } else {
        enqueueBytes(c, buffer, info.offset, info.length);
        if (r !== undefined) commitPulls(c, processPulls(c));
      }
      pullIfNeeded(c);
    }
    function respond(c, bytes, replacement) {
      const d = c.pending.head.value;
      if (replacement !== undefined) {
        const info = viewInfo(replacement);
        if (c.stream.status === 'closed' ? info.length !== 0 : info.length === 0) throw new TypeErrorCtor('Invalid response view length');
        if (info.offset !== d.offset + d.filled || bytesOp(1, info.buffer) !== d.bufferByteLength || info.length + d.filled > d.length) throw new RangeErrorCtor('Invalid response view');
        bytes = info.length; d.buffer = transferBuffer(info.buffer);
      } else {
        if (c.stream.status === 'closed' ? bytes !== 0 : bytes === 0) throw new TypeErrorCtor('Invalid response byte count');
        if (d.filled + bytes > d.length) throw new RangeErrorCtor('Too many response bytes');
        d.buffer = transferBuffer(d.buffer);
      }
      invalidateBYOB(c);
      if (c.stream.status === 'closed') {
        if (d.readerType === 'none') shiftNode(c.pending);
        if (c.stream.readerState !== undefined && c.stream.readerState.kind === 'byobReader') {
          const filled = c.pending.head; clearNode(c.pending); commitPulls(c, filled);
        }
      } else {
        d.filled += bytes;
        if (d.readerType === 'none') {
          shiftNode(c.pending);
          if (d.filled) { const copy = cloneBytes(d.buffer, d.offset, d.filled); enqueueBytes(c, bytesOp(4, copy), 0, d.filled); }
          commitPulls(c, processPulls(c));
        } else if (d.filled >= d.minimum) {
          shiftNode(c.pending);
          const remainder = d.filled % d.element;
          if (remainder) { const copy = cloneBytes(d.buffer, d.offset + d.filled - remainder, remainder); enqueueBytes(c, bytesOp(4, copy), 0, remainder); d.filled -= remainder; }
          const filled = processPulls(c); commitPull(c, d); commitPulls(c, filled);
        }
      }
      pullIfNeeded(c);
    }
    class ReadableStreamBYOBReader {
      constructor(stream) { if (arguments.length === 0) throw new TypeErrorCtor('Stream required'); setupReader(this, stream, true); }
      get closed() { try { return state(this, 'byobReader').closed; } catch (e) { return rejected(e); } }
      cancel(reason = undefined) { try { const r = state(this, 'byobReader'); if (r.stream === undefined) throw new TypeErrorCtor('Reader released'); return readableCancel(r.stream, reason); } catch (e) { return rejected(e); } }
      read(view, options = undefined) { try { return readInto(state(this, 'byobReader'), view, options); } catch (e) { return rejected(e); } }
      releaseLock() { releaseReader(state(this, 'byobReader')); }
    }
    function getBYOB(c) {
      if (c.byob === null && c.pending.count) {
        const d = c.pending.head.value;
        const request = create(ReadableStreamBYOBRequest.prototype);
        bind(request, {kind: 'byobRequest', c: c, view: new Uint8(d.buffer, d.offset + d.filled, d.length - d.filled)});
        c.byob = request;
      }
      return c.byob;
    }
    class ReadableByteStreamController {
      constructor() { throw new TypeErrorCtor('Illegal constructor'); }
      get byobRequest() { return getBYOB(state(this, 'byteController')); }
      get desiredSize() { return desired(state(this, 'byteController')); }
      close() { byteClose(state(this, 'byteController')); }
      enqueue(chunk) { if (arguments.length === 0) throw new TypeErrorCtor('Chunk required'); byteEnqueue(state(this, 'byteController'), chunk); }
      error(e = undefined) { readableError(state(this, 'byteController').stream, e); }
    }
    class ReadableStreamBYOBRequest {
      constructor() { throw new TypeErrorCtor('Illegal constructor'); }
      get view() { return state(this, 'byobRequest').view; }
      respond(bytesWritten) {
        const r = state(this, 'byobRequest');
        if (arguments.length === 0) throw new TypeErrorCtor('Byte count required');
        let n = +bytesWritten;
        if (n !== n || n < 0 || n === Infinity || n >= 18446744073709551616) throw new TypeErrorCtor('Invalid response count');
        n = floor(n);
        if (r.c === undefined) throw new TypeErrorCtor('Request is invalidated');
        viewInfo(r.view); respond(r.c, n, undefined);
      }
      respondWithNewView(view) {
        const r = state(this, 'byobRequest'); const info = viewInfo(view);
        if (bytesOp(3, info.buffer)) throw new TypeErrorCtor('Detached response view');
        if (r.c === undefined) throw new TypeErrorCtor('Request is invalidated');
        respond(r.c, 0, view);
      }
    }
    const asyncIteratorBase = getPrototype(getPrototype((async function* () {}).prototype));
    const asyncIteratorPrototype = create(asyncIteratorBase);
    function iteratorStep(it, returning, value) {
      const i = state(it, 'asyncIterator');
      function step() {
        if (i.finished) return {value: returning ? value : undefined, done: true};
        if (returning) {
          i.finished = true;
          if (!i.preventCancel) {
            const p = readableCancel(i.reader.stream, value); releaseReader(i.reader);
            return chain(p, function () { return {value: value, done: true}; });
          }
          releaseReader(i.reader); return {value: value, done: true};
        }
        return chain(readDefault(i.reader, true), function (result) {
          if (result.done) { i.finished = true; releaseReader(i.reader); }
          return result;
        }, function (e) { i.finished = true; releaseReader(i.reader); throw e; });
      }
      const result = i.ongoing === undefined ? promiseResolve(step()) : chain(i.ongoing, step, step);
      i.ongoing = result;
      react(result, function () { if (i.ongoing === result) i.ongoing = undefined; }, function () { if (i.ongoing === result) i.ongoing = undefined; });
      return result;
    }
    define(asyncIteratorPrototype, 'next', {value: function next() { try { return iteratorStep(this, false, undefined); } catch (e) { return rejected(e); } }, writable: true, configurable: true, enumerable: true});
    define(asyncIteratorPrototype, 'return', {value: function iteratorReturn(value) { try { return iteratorStep(this, true, value); } catch (e) { return rejected(e); } }, writable: true, configurable: true, enumerable: true});
    function makeReadable(source, strategy) {
      setPrototype(source, null); if (strategy !== undefined) setPrototype(strategy, null);
      const stream = new ReadableStream(source, strategy); state(stream).c.internal = true; return stream;
    }
    function makeWritable(sink, strategy) {
      setPrototype(sink, null); if (strategy !== undefined) setPrototype(strategy, null);
      const stream = new WritableStream(sink, strategy); state(stream).c.internal = true; return stream;
    }
    function streamFrom(iterable) {
      if (!object(iterable)) throw new TypeErrorCtor('Value is not iterable');
      let method = iterable[asyncIteratorSymbol], sync = false;
      if (method === undefined || method === null) { method = iterable[iteratorSymbol]; sync = true; }
      if (typeof method !== 'function') throw new TypeErrorCtor('Value is not iterable');
      const iterator = call0(method, iterable);
      if (!object(iterator)) throw new TypeErrorCtor('Iterator must be an object');
      const next = iterator.next;
      const stream = makeReadable({
        pull(controller) {
          const resultPromise = newPromise();
          function fail(e) { rejectPromise(resultPromise, e); }
          function enqueue(value) {
            try { defaultEnqueue(state(controller), value); fulfill(resultPromise, undefined); } catch (e) { fail(e); }
          }
          react(invoke(next, iterator, undefined, undefined, 0), function (result) {
            try {
              if (!object(result)) throw new TypeErrorCtor('Iterator result must be an object');
              if (result.done) { defaultClose(state(controller)); fulfill(resultPromise, undefined); return; }
              if (sync) react(promiseResolve(result.value), enqueue, fail);
              else enqueue(result.value);
            } catch (e) { fail(e); }
          }, fail);
          return resultPromise;
        },
        cancel(reason) {
          const ret = iterator.return;
          if (ret === undefined || ret === null) return undefined;
          return chain(invoke(ret, iterator, reason, undefined, 1), function (result) { if (!object(result)) throw new TypeErrorCtor('Iterator return result must be an object'); });
        }
      }, {highWaterMark: 0});
      return stream;
    }
    function tee(s, stream, cloneForBranch2 = undefined) {
      let reader = new ReadableStreamDefaultReader(stream), reading = false;
      const cancelled = [false, false], reasons = [undefined, undefined], again = [false, false];
      const controllers = [], branches = [], cancelPromise = newPromise();
      function forwardErrors(observed) {
        react(state(observed).closed, undefined, function (e) {
          if (observed !== reader) return;
          for (let j = 0; j < 2; j++) readableError(state(branches[j]), e);
          if (!cancelled[0] || !cancelled[1]) fulfill(cancelPromise, undefined);
        });
      }
      function readBranch(index) {
        if (reading) { again[index] = true; return resolved(undefined); }
        reading = true;
        const branchController = state(controllers[index]);
        const useBYOB = s.c.bytes && branchController.pending.count > 0;
        if (s.c.bytes && (state(reader).kind === 'byobReader') !== useBYOB) {
          releaseReader(state(reader));
          reader = useBYOB ? new ReadableStreamBYOBReader(stream) : new ReadableStreamDefaultReader(stream);
          forwardErrors(reader);
        }
        const steps = {
          error() { reading = false; },
          close(value) { deliver({value: value, done: true}); },
          chunk(value) { deliver({value: value, done: false}); }
        };
        function deliver(result) {
          if (result.done) {
            reading = false;
            for (let j = 0; j < 2; j++) if (!cancelled[j]) {
              const c = state(controllers[j]);
              if (s.c.bytes) {
                byteClose(c);
                if (c.pending.count) {
                  if (useBYOB && j === index) respond(c, 0, result.value);
                  else respond(c, 0, undefined);
                }
              } else defaultClose(c);
            }
            if (!cancelled[0] || !cancelled[1]) fulfill(cancelPromise, undefined);
            return;
          }
          // The standard queues tee chunk steps, rather than forwarding from
          // the source read's reaction itself.
          react(resolved(undefined), function () {
            again[0] = false; again[1] = false;
            try {
              if (s.c.bytes) {
                const info = viewInfo(result.value);
                const copy = !cancelled[0] && !cancelled[1] ? cloneBytes(info.buffer, info.offset, info.length) : undefined;
                if (useBYOB) {
                  if (!cancelled[index]) respond(state(controllers[index]), 0, result.value);
                  if (!cancelled[1-index]) byteEnqueue(state(controllers[1-index]), cancelled[index] ? result.value : copy);
                } else {
                  if (!cancelled[0]) byteEnqueue(state(controllers[0]), result.value);
                  if (!cancelled[1]) byteEnqueue(state(controllers[1]), cancelled[0] ? result.value : copy);
                }
              } else {
                const second=!cancelled[1]&&cloneForBranch2!==undefined?call1(cloneForBranch2,undefined,result.value):result.value;
                if (!cancelled[0]) defaultEnqueue(state(controllers[0]), result.value);
                if (!cancelled[1]) defaultEnqueue(state(controllers[1]), second);
              }
            } catch (e) { for (let j = 0; j < 2; j++) readableError(state(branches[j]), e); resolvePromise(cancelPromise, readableCancel(s, e)); }
            reading = false;
            if (again[0]) readBranch(0); else if (again[1]) readBranch(1);
          });
        }
        if (useBYOB) readInto(state(reader), state(getBYOB(branchController)).view, undefined, true, steps);
        else readDefault(state(reader), true, steps);
        return resolved(undefined);
      }
      for (let j = 0; j < 2; j++) {
        const branch = makeReadable({type: s.c.bytes ? 'bytes' : undefined,
          start(c) { defineIndex(controllers, j, c); }, pull() { return readBranch(j); },
          cancel(reason) { cancelled[j] = true; reasons[j] = reason; if (cancelled[1-j]) resolvePromise(cancelPromise, readableCancel(s, [reasons[0], reasons[1]])); return cancelPromise; }
        });
        defineIndex(branches, j, branch);
      }
      forwardErrors(reader);
      return branches;
    }
    // WritableStream and its writer/controller. Erroring is a separate state:
    // outstanding sink work finishes before queued requests are rejected.
    function clearWritableAlgorithms(c) { c.write = undefined; c.close = undefined; c.abort = undefined; c.size = undefined; c.sink = undefined; c.onWriteOk = undefined; c.onWriteErr = undefined; }
    function updateBackpressure(s, backpressure) {
      if (s.backpressure === backpressure) return undefined;
      s.backpressure = backpressure;
      const w = s.writerState;
      if (w === undefined) return undefined;
      if (w.pipe) {
        if (!backpressure) { const wake = w.pipeWake; w.pipeWake = undefined; return wake; }
        return undefined;
      }
      if (backpressure) w.ready = newPromise(); else fulfill(w.ready, undefined);
      return undefined;
    }
    function rejectCloseAndClosed(s) {
      if (s.closeRequest !== undefined) { rejectPromise(s.closeRequest, s.error); s.closeRequest = undefined; }
      const w = s.writerState;
      if (w !== undefined) {
        if (w.closed !== undefined) { rejectPromise(w.closed, s.error); handled(w.closed); }
        else if (w.onError !== undefined) w.onError(s.error);
      }
    }
    function finishErroring(s) {
      s.status = 'errored'; clear(s.c.queue);
      while (s.writeRequests.count) rejectPromise(shift(s.writeRequests), s.error);
      const pending = s.pendingAbort;
      if (pending === undefined) { clearWritableAlgorithms(s.c); rejectCloseAndClosed(s); return; }
      s.pendingAbort = undefined;
      if (pending.wasErroring) {
        rejectPromise(pending.promise, s.error); clearWritableAlgorithms(s.c); rejectCloseAndClosed(s); return;
      }
      const p = invoke(s.c.abort, s.c.sink, pending.reason, undefined, 1, s.c.internal);
      clearWritableAlgorithms(s.c);
      react(p, function () { fulfill(pending.promise, undefined); rejectCloseAndClosed(s); }, function (e) { rejectPromise(pending.promise, e); rejectCloseAndClosed(s); });
    }
    function startErroring(s, e) {
      if (s.status !== 'writable') return;
      s.status = 'erroring'; s.error = e;
      const w = s.writerState;
      if (w !== undefined && w.ready !== undefined) {
        if (promiseState(w.ready) === 0) rejectPromise(w.ready, e); else w.ready = rejected(e);
        handled(w.ready);
      }
      if (s.inFlightWrite === undefined && s.inFlightClose === undefined && s.c.started) finishErroring(s);
    }
    function dealRejection(s, e) {
      if (s.status === 'writable') startErroring(s, e);
      else if (s.status === 'erroring') finishErroring(s);
    }
    function writableAbort(s, reason) {
      if (s.status === 'closed' || s.status === 'errored') return resolved(undefined);
      abortOp(1, s.c.signal, reason);
      // Abort algorithms can synchronously close or error the stream.
      if (s.status === 'closed' || s.status === 'errored') return resolved(undefined);
      if (s.pendingAbort !== undefined) return s.pendingAbort.promise;
      const wasErroring = s.status === 'erroring', p = newPromise();
      s.pendingAbort = {promise: p, reason: wasErroring ? undefined : reason, wasErroring: wasErroring};
      if (!wasErroring) startErroring(s, reason);
      return p;
    }
    function runWritableClose(s, c) {
      s.inFlightClose = s.closeRequest; s.closeRequest = undefined;
      const p = invoke(c.close, c.sink, undefined, undefined, 0, c.internal); clearWritableAlgorithms(c);
      react(p, function () {
        fulfill(s.inFlightClose, undefined); s.inFlightClose = undefined;
        if (s.status === 'erroring') {
          s.error = undefined;
          if (s.pendingAbort !== undefined) { fulfill(s.pendingAbort.promise, undefined); s.pendingAbort = undefined; }
        }
        s.status = 'closed';
        const w = s.writerState;
        if (w !== undefined) {
          if (w.closed !== undefined) fulfill(w.closed, undefined);
          else if (w.onClose !== undefined) w.onClose();
        }
      }, function (e) {
        rejectPromise(s.inFlightClose, e); s.inFlightClose = undefined;
        if (s.pendingAbort !== undefined) { rejectPromise(s.pendingAbort.promise, e); s.pendingAbort = undefined; }
        dealRejection(s, e);
      });
    }
    function writableClose(s) {
      if (s.status === 'closed' || s.status === 'errored') return rejected(new TypeErrorCtor('Stream cannot close'));
      if (s.closeRequest !== undefined || s.inFlightClose !== undefined) return rejected(new TypeErrorCtor('Close already requested'));
      const p = newPromise(); s.closeRequest = p;
      const w = s.writerState;
      if (w !== undefined && s.backpressure && s.status === 'writable' && w.ready !== undefined) fulfill(w.ready, undefined);
      const c = s.c;
      if (c.started && s.inFlightWrite === undefined && s.inFlightClose === undefined && s.status === 'writable' && c.queue.count === 0) {
        runWritableClose(s, c);
        return p;
      }
      push(c.queue, INTERNAL, 0); advanceWritable(c); return p;
    }
    function ensureWriteHandlers(c) {
      if (c.onWriteOk !== undefined) return;
      const s = c.stream;
      c.onWriteOk = function () {
        if (s.inFlightWrite !== INTERNAL) fulfill(s.inFlightWrite, undefined);
        s.inFlightWrite = undefined;
        shift(c.queue);
        let wake;
        if (s.status === 'writable' && s.closeRequest === undefined && s.inFlightClose === undefined) {
          wake = updateBackpressure(s, c.hwm - c.queue.total <= 0);
        }
        advanceWritable(c);
        if (wake !== undefined) wake();
      };
      c.onWriteErr = function (e) {
        if (s.inFlightWrite !== INTERNAL) rejectPromise(s.inFlightWrite, e);
        s.inFlightWrite = undefined;
        if (s.status === 'writable') clearWritableAlgorithms(c);
        dealRejection(s, e);
      };
    }
    function advanceWritable(c) {
      const s = c.stream;
      if (!c.started || s.inFlightWrite !== undefined || s.inFlightClose !== undefined) return;
      if (s.status === 'erroring') { finishErroring(s); return; }
      if (s.status !== 'writable' || !c.queue.count) return;
      const value = peek(c.queue);
      if (value === INTERNAL) {
        shift(c.queue);
        runWritableClose(s, c);
        return;
      }
      s.inFlightWrite = shift(s.writeRequests);
      ensureWriteHandlers(c);
      react(invoke(c.write, c.sink, value, c.object, 2, c.internal), c.onWriteOk, c.onWriteErr);
    }
    function setupWriter(writer, stream) {
      const s = state(stream, 'writable');
      if (s.writer !== undefined) throw new TypeErrorCtor('Stream is locked');
      const w = bind(writer, {kind: 'writer', stream: s, ready: newPromise(), closed: newPromise(), pipe: false, pipeWake: undefined, onClose: undefined, onError: undefined});
      s.writer = writer; s.writerState = w;
      if (s.status === 'writable') {
        if (!s.backpressure || s.closeRequest !== undefined || s.inFlightClose !== undefined) fulfill(w.ready, undefined);
      } else if (s.status === 'erroring') { rejectPromise(w.ready, s.error); handled(w.ready); }
      else if (s.status === 'closed') { fulfill(w.ready, undefined); fulfill(w.closed, undefined); }
      else { rejectPromise(w.ready, s.error); rejectPromise(w.closed, s.error); handled(w.ready); handled(w.closed); }
      return w;
    }
    function releaseWriter(w) {
      const s = w.stream;
      if (s === undefined) return;
      w.pipe = false; w.pipeWake = undefined;
      const e = new TypeErrorCtor('Writer lock released');
      if (promiseState(w.ready) === 0) rejectPromise(w.ready, e); else w.ready = rejected(e);
      if (promiseState(w.closed) === 0) rejectPromise(w.closed, e); else w.closed = rejected(e);
      handled(w.ready); handled(w.closed);
      s.writer = undefined; s.writerState = undefined; w.stream = undefined;
    }
    function releasePipeWriter(w) {
      const s = w.stream;
      if (s === undefined) return;
      w.pipe = false; w.pipeWake = undefined;
      w.onClose = undefined; w.onError = undefined;
      s.writer = undefined; s.writerState = undefined; w.stream = undefined;
    }
    function pipeWriteChunk(w, chunk) {
      const s = w.stream;
      if (s === undefined) return rejected(new TypeErrorCtor('Writer released'));
      const c = s.c;
      if (!c.started || s.inFlightWrite !== undefined || s.inFlightClose !== undefined ||
          s.status !== 'writable' || s.closeRequest !== undefined || s.writeRequests.count !== 0) {
        return writeChunk(w, chunk);
      }
      let size;
      try { size = c.size === undefined ? 1 : call1(c.size, undefined, chunk); }
      catch (e) { if (s.status === 'writable') { clearWritableAlgorithms(c); startErroring(s, e); } size = 1; }
      if (w.stream !== s) return rejected(new TypeErrorCtor('Writer released during size'));
      if (s.status === 'errored' || s.status === 'erroring') return rejected(s.error);
      if (s.closeRequest !== undefined || s.inFlightClose !== undefined || s.status === 'closed') return rejected(new TypeErrorCtor('Stream cannot write'));
      try {
        size = +size;
        if (size !== size || size < 0 || size === Infinity) throw new RangeErrorCtor('Invalid chunk size');
        push(c.queue, chunk, size);
      } catch (e) { clearWritableAlgorithms(c); startErroring(s, e); return rejected(e); }
      if (s.status === 'writable' && s.closeRequest === undefined && s.inFlightClose === undefined) updateBackpressure(s, c.hwm - c.queue.total <= 0);
      if (s.status === 'erroring') { finishErroring(s); return rejected(s.error); }
      if (s.status !== 'writable') return RESOLVED_UNDEFINED;
      s.inFlightWrite = INTERNAL;
      ensureWriteHandlers(c);
      const onOk = c.onWriteOk, onErr = c.onWriteErr;
      let wp;
      if (c.write === undefined) {
        wp = RESOLVED_UNDEFINED;
      } else {
        try {
          const val = call2(c.write, c.sink, chunk, c.object);
          wp = val === undefined ? RESOLVED_UNDEFINED : (c.internal && isPromise(val) ? val : promiseResolve(val));
        } catch (e) { wp = rejected(e); }
      }
      react(wp, onOk, onErr);
      return wp;
    }
    function writeChunk(w, chunk) {
      const s = w.stream;
      if (s === undefined) return rejected(new TypeErrorCtor('Writer released'));
      const c = s.c;
      let size;
      try { size = c.size === undefined ? 1 : call1(c.size, undefined, chunk); }
      catch (e) { if (s.status === 'writable') { clearWritableAlgorithms(c); startErroring(s, e); } size = 1; }
      if (w.stream !== s) return rejected(new TypeErrorCtor('Writer released during size'));
      if (s.status === 'errored' || s.status === 'erroring') return rejected(s.error);
      if (s.closeRequest !== undefined || s.inFlightClose !== undefined || s.status === 'closed') return rejected(new TypeErrorCtor('Stream cannot write'));
      const p = newPromise(); push(s.writeRequests, p, 0);
      try {
        size = +size;
        if (size !== size || size < 0 || size === Infinity) throw new RangeErrorCtor('Invalid chunk size');
        push(c.queue, chunk, size);
      } catch (e) { clearWritableAlgorithms(c); startErroring(s, e); return p; }
      if (s.status === 'writable' && s.closeRequest === undefined && s.inFlightClose === undefined) updateBackpressure(s, c.hwm - c.queue.total <= 0);
      advanceWritable(c); return p;
    }
    class WritableStream {
      constructor(underlyingSink = undefined, strategy = undefined) {
        const st = dictionary(strategy), high = member(st, 'highWaterMark'), size = member(st, 'size');
        if (underlyingSink !== undefined && !object(underlyingSink)) throw new TypeErrorCtor('Sink must be an object');
        const sink = dictionary(underlyingSink);
        const abort = callback(sink, 'abort'), close = callback(sink, 'close'), start = callback(sink, 'start');
        const type = member(sink, 'type'), write = callback(sink, 'write');
        if (type !== undefined) throw new RangeErrorCtor('Invalid sink type');
        const sizeFn = sizeAlgorithm(size), highWaterMark = hwm(high, 1);
        const s = bind(this, {kind: 'writable', status: 'writable', error: undefined, writer: undefined, writerState: undefined,
          writeRequests: queue(), inFlightWrite: undefined, closeRequest: undefined, inFlightClose: undefined, pendingAbort: undefined,
          backpressure: highWaterMark <= 0, c: undefined});
        const controller = create(WritableStreamDefaultController.prototype);
        const c = bind(controller, {kind: 'writableController', object: controller, stream: s, queue: queue(), hwm: highWaterMark,
          size: sizeFn, internal: false, sink: underlyingSink, write: write, close: close, abort: abort, started: false,
          signal: abortOp(0, undefined, undefined), onWriteOk: undefined, onWriteErr: undefined});
        s.c = c;
        const result = start === undefined ? undefined : call1(start, underlyingSink, controller);
        if (result === undefined) {
          react(RESOLVED_UNDEFINED, function () { c.started = true; advanceWritable(c); }, undefined);
        } else {
          react(promiseResolve(result), function () { c.started = true; advanceWritable(c); }, function (e) { c.started = true; dealRejection(s, e); });
        }
      }
      get locked() { return state(this, 'writable').writer !== undefined; }
      abort(reason = undefined) { try { const s = state(this, 'writable'); if (s.writer !== undefined) throw new TypeErrorCtor('Stream is locked'); return writableAbort(s, reason); } catch (e) { return rejected(e); } }
      close() { try { const s = state(this, 'writable'); if (s.writer !== undefined) throw new TypeErrorCtor('Stream is locked'); return writableClose(s); } catch (e) { return rejected(e); } }
      getWriter() { state(this, 'writable'); return new WritableStreamDefaultWriter(this); }
    }
    class WritableStreamDefaultWriter {
      constructor(stream) { setupWriter(this, stream); }
      get closed() { try { return state(this, 'writer').closed; } catch (e) { return rejected(e); } }
      get ready() { try { return state(this, 'writer').ready; } catch (e) { return rejected(e); } }
      get desiredSize() { const w = state(this, 'writer'); if (w.stream === undefined) throw new TypeErrorCtor('Writer released'); const s = w.stream; return s.status === 'erroring' || s.status === 'errored' ? null : s.status === 'closed' ? 0 : s.c.hwm - s.c.queue.total; }
      abort(reason = undefined) { try { const w = state(this, 'writer'); if (w.stream === undefined) throw new TypeErrorCtor('Writer released'); return writableAbort(w.stream, reason); } catch (e) { return rejected(e); } }
      close() { try { const w = state(this, 'writer'); if (w.stream === undefined) throw new TypeErrorCtor('Writer released'); return writableClose(w.stream); } catch (e) { return rejected(e); } }
      write(chunk = undefined) { try { return writeChunk(state(this, 'writer'), chunk); } catch (e) { return rejected(e); } }
      releaseLock() { releaseWriter(state(this, 'writer')); }
    }
    class WritableStreamDefaultController {
      constructor() { throw new TypeErrorCtor('Illegal constructor'); }
      get signal() { return state(this, 'writableController').signal; }
      error(e = undefined) { const c = state(this, 'writableController'); if (c.stream.status === 'writable') { clearWritableAlgorithms(c); startErroring(c.stream, e); } }
    }
    const countSize = {size() { return 1; }}.size;
    const byteSize = {size(chunk) { return chunk.byteLength; }}.size;
    function setupStrategy(self, init, kind) {
      if (init === undefined) throw new TypeErrorCtor('Strategy init required');
      const opts = dictionary(init), high = member(opts, 'highWaterMark');
      if (high === undefined) throw new TypeErrorCtor('highWaterMark required');
      bind(self, {kind: kind, high: +high});
    }
    class ByteLengthQueuingStrategy {
      constructor(init) { setupStrategy(this, init, 'byteStrategy'); }
      get highWaterMark() { return state(this, 'byteStrategy').high; }
      get size() { state(this, 'byteStrategy'); return byteSize; }
    }
    class CountQueuingStrategy {
      constructor(init) { setupStrategy(this, init, 'countStrategy'); }
      get highWaterMark() { return state(this, 'countStrategy').high; }
      get size() { state(this, 'countStrategy'); return countSize; }
    }

    const DEFAULT_PIPE_OPTIONS = {preventAbort: false, preventCancel: false, preventClose: false, signal: undefined};
    function pipeOptions(options) {
      if (options === undefined || options === null) return DEFAULT_PIPE_OPTIONS;
      const o = dictionary(options);
      const preventAbort = !!member(o, 'preventAbort'), preventCancel = !!member(o, 'preventCancel'), preventClose = !!member(o, 'preventClose');
      const signal = member(o, 'signal');
      if (signal !== undefined) abortOp(2, signal, undefined); // intrinsic brand check
      return {preventAbort, preventCancel, preventClose, signal};
    }
    function pipeTo(s, d, options) {
      if (s.reader !== undefined || d.writer !== undefined) throw new TypeErrorCtor('Stream is locked');
      const r = {kind: 'reader', stream: s, requests: queue(), closed: undefined, onClose: undefined, onError: undefined};
      const w = {kind: 'writer', stream: d, ready: undefined, closed: undefined, pipe: true, pipeWake: undefined, onClose: undefined, onError: undefined};
      s.reader = r; s.readerState = r; s.disturbed = true;
      d.writer = w; d.writerState = w;
      const result = newPromise();
      let shuttingDown = false, finalized = false, inRead = false, pipeCounted = false, lastWrite = RESOLVED_UNDEFINED, abortToken;
      function setPipeActive(active) {
        if (active) {
          if (!pipeCounted && !finalized && !shuttingDown) {
            pipeCounted = true;
            activePipeCount++;
          }
        } else if (pipeCounted) {
          pipeCounted = false;
          activePipeCount--;
        }
      }
      function finalize(error, failed) {
        if (finalized) return; finalized = true;
        setPipeActive(false);
        if (abortToken !== undefined) { abortOp(5, abortToken, undefined); abortToken = undefined; }
        releasePipeWriter(w); releasePipeReader(r);
        if (failed) rejectPromise(result, error); else fulfill(result, undefined);
      }
      function waitWrites(next) {
        const current = lastWrite;
        function done() { if (current !== lastWrite) waitWrites(next); else next(); }
        react(current, done, done);
      }
      function shutdown(action, error, failed) {
        if (shuttingDown) return; shuttingDown = true;
        setPipeActive(false);
        w.pipeWake = undefined;
        function complete() {
          if (action === undefined) { finalize(error, failed); return; }
          let p;
          try { p = action(); } catch (e) { finalize(e, true); return; }
          react(p, function () { finalize(error, failed); }, function (e) { finalize(e, true); });
        }
        if (d.status === 'writable' && d.closeRequest === undefined && d.inFlightClose === undefined) waitWrites(complete);
        else complete();
      }
      function sourceError(e) { shutdown(options.preventAbort ? undefined : function () { return writableAbort(d, e); }, e, true); }
      function destError(e) { shutdown(options.preventCancel ? undefined : function () { return readableCancel(s, e); }, e, true); }
      function sourceClose() {
        shutdown(options.preventClose ? undefined : function () {
          if (d.closeRequest !== undefined || d.inFlightClose !== undefined || d.status === 'closed') return RESOLVED_UNDEFINED;
          if (d.status === 'errored') return rejected(d.error);
          return writableClose(d);
        }, undefined, false);
      }
      function destClose() { const e = new TypeErrorCtor('Destination closed'); shutdown(options.preventCancel ? undefined : function () { return readableCancel(s, e); }, e, true); }
      function abortPipe() {
        const reason = abortOp(3, options.signal, undefined);
        shutdown(function () {
          // Both actions start synchronously; rejection is Promise.all's first
          // rejecting reaction, without accessing a mutable Promise.all.
          const a = !options.preventAbort && d.status === 'writable' ? writableAbort(d, reason) : RESOLVED_UNDEFINED;
          const b = !options.preventCancel && s.status === 'readable' ? readableCancel(s, reason) : RESOLVED_UNDEFINED;
          const p = newPromise(); let left = 2;
          function success() { if (--left === 0) fulfill(p, undefined); }
          function failure(e) { rejectPromise(p, e); }
          react(a, success, failure); react(b, success, failure); return p;
        }, reason, true);
      }
      if (options.signal !== undefined) {
        if (abortOp(2, options.signal, undefined)) { abortPipe(); return result; }
        abortToken = abortOp(4, options.signal, abortPipe);
      }
      function checkStates() {
        if (shuttingDown) return true;
        if (s.status === 'errored') { sourceError(s.error); return true; }
        if (d.status === 'errored') { destError(d.error); return true; }
        if (s.status === 'closed') { sourceClose(); return true; }
        if (d.closeRequest !== undefined || d.inFlightClose !== undefined || d.status === 'closed') { destClose(); return true; }
        return false;
      }
      function deferredSourceClose() { if (!shuttingDown) sourceClose(); }
      r.onClose = function () {
        if (shuttingDown || inRead) return;
        react(RESOLVED_UNDEFINED, deferredSourceClose);
      };
      r.onError = function (e) {
        if (shuttingDown) return;
        react(RESOLVED_UNDEFINED, function () { if (!shuttingDown) sourceError(e); });
      };
      w.onClose = function () {
        if (shuttingDown) return;
        react(RESOLVED_UNDEFINED, function () { if (!shuttingDown) destClose(); });
      };
      w.onError = function (e) {
        if (shuttingDown) return;
        react(RESOLVED_UNDEFINED, function () { if (!shuttingDown) destError(e); });
      };
      function deliverChunk(value) {
        if (shuttingDown) return;
        lastWrite = pipeWriteChunk(w, value);
        if (promiseState(lastWrite) !== 1) handled(lastWrite);
        if (!shuttingDown) loop();
      }
      const readSteps = {
        chunk: deliverChunk,
        close() { if (!shuttingDown) sourceClose(); },
        error: sourceError,
      };
      function onReady() {
        if (checkStates()) return;
        const sc = s.c;
        // Direct single-chunk fast path for lazy string-backed Response bodies:
        // UTF-8 encode once and write straight to the writable sink without
        // allocating a Blob, a second ReadableStream, or a byte-queue node.
        if (s.lazyText !== undefined && s.status === 'readable') {
          const text = s.lazyText, encode = s.lazyEncode;
          s.lazyText = undefined; s.vmText = undefined; s.lazyEncode = undefined;
          sc.source = undefined; sc.pull = undefined;
          if (text.length === 0) {
            inRead = true;
            clearReadableAlgorithms(sc);
            readableClose(s);
            inRead = false;
            sourceClose();
            return;
          }
          const dc = d.c;
          if (dc.started && d.inFlightWrite === undefined && d.inFlightClose === undefined &&
              d.status === 'writable' && d.closeRequest === undefined &&
              d.writeRequests.count === 0 && dc.queue.count === 0 &&
              dc.size === undefined && dc.hwm >= 1) {
            const wf = dc.write;
            if (wf === undefined) {
              inRead = true;
              clearReadableAlgorithms(sc);
              readableClose(s);
              inRead = false;
              sourceClose();
              return;
            }
            const chunk = call1(encode, undefined, text);
            d.inFlightWrite = INTERNAL;
            let val, threw = false, err;
            try { val = call2(wf, dc.sink, chunk, dc.object); }
            catch (e) { threw = true; err = e; }
            if (!threw && (val === undefined || (isPromise(val) && promiseState(val) === 1)) &&
                d.status === 'writable' && d.closeRequest === undefined &&
                d.inFlightClose === undefined && w.stream === d && !shuttingDown) {
              d.inFlightWrite = undefined;
              inRead = true;
              clearReadableAlgorithms(sc);
              if (s.status === 'readable') readableClose(s);
              inRead = false;
              if (options.signal !== undefined && abortOp(2, options.signal, undefined)) {
                abortPipe(); return;
              }
              sourceClose();
              return;
            }
            push(dc.queue, chunk, 1);
            if (d.status === 'writable' && d.closeRequest === undefined && d.inFlightClose === undefined) {
              updateBackpressure(d, dc.hwm - dc.queue.total <= 0);
            }
            ensureWriteHandlers(dc);
            const wp = threw ? rejected(err) : (val === undefined ? RESOLVED_UNDEFINED : (dc.internal && isPromise(val) ? val : promiseResolve(val)));
            react(wp, dc.onWriteOk, dc.onWriteErr);
            inRead = true;
            clearReadableAlgorithms(sc);
            if (s.status === 'readable') readableClose(s);
            inRead = false;
            lastWrite = wp;
            if (promiseState(wp) !== 1) handled(wp);
            if (!shuttingDown) loop();
            return;
          }
          const chunk = call1(encode, undefined, text);
          const wp = pipeWriteChunk(w, chunk);
          inRead = true;
          clearReadableAlgorithms(sc);
          if (s.status === 'readable') readableClose(s);
          inRead = false;
          lastWrite = wp;
          if (promiseState(wp) !== 1) handled(wp);
          if (!shuttingDown) loop();
          return;
        }
        if (!sc.bytes && sc.queue.count > 0 && s.status === 'readable') {
          setPipeActive(true);
          const dc = d.c;
          // Fast batch drain for queued default-readable chunks into a ready
          // writable sink when writes complete synchronously (returning
          // undefined or an already-fulfilled Promise). Capped to 8 chunks per
          // microtask turn when multiple pipes are active (32 for a single pipe)
          // so concurrent streams and AbortSignal interleave without blocking.
          if (dc.started && d.inFlightWrite === undefined && d.inFlightClose === undefined &&
              d.status === 'writable' && d.closeRequest === undefined &&
              d.writeRequests.count === 0 && dc.queue.count === 0 &&
              dc.size === undefined && dc.hwm >= 1) {
            const sig = options.signal;
            const sq = sc.queue;
            const wf = dc.write, sink = dc.sink, dcObj = dc.object;
            let startHead = sq.head, startItems = sq.items;
            let budget = activePipeCount > 1 ? 8 : 32;
            inRead = true;
            while (budget-- > 0 && sq.count > 0) {
              const h = sq.head, items = sq.items, sizes = sq.sizes;
              if (items !== startItems) { startItems = items; startHead = h; }
              const chunk = items[h];
              const rem = sq.count - 1;
              sq.count = rem;
              if (rem === 0) {
                sq.head = 0; sq.tail = 0; sq.total = 0; sq.sizes = null; sq.items = null;
                startItems = null; startHead = 0;
              } else {
                sq.head = h + 1;
                if (sizes === null && sq.unit === 1) {
                  sq.total = rem;
                } else {
                  const sz = sizes === null ? sq.unit : sizes[h];
                  if (sizes !== null) defineIndex(sizes, h, 0);
                  sq.total -= sz;
                  if (sq.total < 0) sq.total = 0;
                }
              }
              const closing = sc.closeRequested && rem === 0;
              if (closing) { clearReadableAlgorithms(sc); readableClose(s); }
              else if (rem === 0 && sc.pull !== undefined) pullIfNeeded(sc);
              if (shuttingDown) {
                if (startItems !== null && sq.items === startItems) {
                  for (let k = startHead; k < sq.head; k++) defineIndex(startItems, k, undefined);
                }
                inRead = false; return;
              }
              if (wf === undefined) {
                if (closing || s.status !== 'readable') break;
                if (sig !== undefined && abortOp(2, sig, undefined)) {
                  if (startItems !== null && sq.items === startItems) {
                    for (let k = startHead; k < sq.head; k++) defineIndex(startItems, k, undefined);
                  }
                  inRead = false; abortPipe(); return;
                }
                continue;
              }
              d.inFlightWrite = INTERNAL;
              let val, threw = false, err;
              try { val = call2(wf, sink, chunk, dcObj); }
              catch (e) { threw = true; err = e; }
              if (!threw && (val === undefined || (isPromise(val) && promiseState(val) === 1)) &&
                  d.status === 'writable' && d.closeRequest === undefined &&
                  d.inFlightClose === undefined && w.stream === d && !shuttingDown) {
                d.inFlightWrite = undefined;
                if (closing || s.status !== 'readable') break;
                if (sig !== undefined && abortOp(2, sig, undefined)) {
                  if (startItems !== null && sq.items === startItems) {
                    for (let k = startHead; k < sq.head; k++) defineIndex(startItems, k, undefined);
                  }
                  inRead = false; abortPipe(); return;
                }
                continue;
              }
              // Slow fallback for pending Promise, thrown error, or sink-triggered erroring/close.
              if (startItems !== null && sq.items === startItems) {
                for (let k = startHead; k < sq.head; k++) defineIndex(startItems, k, undefined);
              }
              inRead = false;
              if (sq.count > 0 && sq.head >= 64 && sq.head * 2 >= sq.tail) compactQueue(sq);
              push(dc.queue, chunk, 1);
              if (d.status === 'writable' && d.closeRequest === undefined && d.inFlightClose === undefined) {
                updateBackpressure(d, dc.hwm - dc.queue.total <= 0);
              }
              ensureWriteHandlers(dc);
              const wp = threw ? rejected(err) : (val === undefined ? RESOLVED_UNDEFINED : (dc.internal && isPromise(val) ? val : promiseResolve(val)));
              react(wp, dc.onWriteOk, dc.onWriteErr);
              lastWrite = wp;
              if (promiseState(wp) !== 1) handled(wp);
              if (!shuttingDown) loop();
              return;
            }
            if (startItems !== null && sq.items === startItems) {
              for (let k = startHead; k < sq.head; k++) defineIndex(startItems, k, undefined);
            }
            inRead = false;
            if (sq.count > 0 && sq.head >= 64 && sq.head * 2 >= sq.tail) compactQueue(sq);
            if (!shuttingDown) {
              if (s.status === 'readable' && sc.queue.count > 0 && sc.pull !== undefined) pullIfNeeded(sc);
              loop();
            }
            return;
          }
          inRead = true;
          const chunk = shift(sc.queue);
          if (sc.closeRequested && !sc.queue.count) { clearReadableAlgorithms(sc); readableClose(s); }
          else pullIfNeeded(sc);
          inRead = false;
          deliverChunk(chunk);
          return;
        }
        if (sc === undefined || (sc.queue.count === 0 && sc.pull === undefined && !sc.pulling)) {
          setPipeActive(false);
        }
        readDefault(r, true, readSteps);
      }
      function loop() {
        if (checkStates()) return;
        if (d.status === 'erroring') { setPipeActive(false); return; }
        if (d.backpressure) { setPipeActive(false); w.pipeWake = onReady; return; }
        const sc = s.c;
        setPipeActive(s.lazyText !== undefined || (sc !== undefined && (sc.queue.count > 0 || sc.pull !== undefined || sc.pulling)));
        react(RESOLVED_UNDEFINED, onReady);
      }
      loop(); return result;
    }
    define(ReadableStream.prototype, 'pipeTo', {value: {pipeTo(destination, options = undefined) {
      try { const s = state(this, 'readable'), d = state(destination, 'writable'); const o = pipeOptions(options); return pipeTo(s, d, o); }
      catch (e) { return rejected(e); }
    }}.pipeTo, writable: true, configurable: true, enumerable: true});
    define(ReadableStream.prototype, 'pipeThrough', {value: {pipeThrough(transform, options = undefined) {
      const s = state(this, 'readable'); const pair = dictionary(transform);
      const readable = member(pair, 'readable'); state(readable, 'readable');
      const writable = member(pair, 'writable'); const d = state(writable, 'writable');
      const o = pipeOptions(options); handled(pipeTo(s, d, o)); return readable;
    }}.pipeThrough, writable: true, configurable: true, enumerable: true});

    function transformBackpressure(s, value) {
      if (s.bpChange !== undefined) fulfill(s.bpChange, undefined);
      s.bpChange = newPromise(); s.backpressure = value;
    }
    function clearTransform(s) { s.transform = undefined; s.flush = undefined; s.cancel = undefined; s.transformer = undefined; }
    function transformErrorWritable(s, e) {
      clearTransform(s);
      const w = s.writableState;
      if (w.status === 'writable') { clearWritableAlgorithms(w.c); startErroring(w, e); }
      if (s.backpressure) transformBackpressure(s, false);
    }
    function transformError(s, e) { readableError(s.readableState, e); transformErrorWritable(s, e); }
    function transformEnqueue(s, chunk) {
      const c = s.readableState.c;
      if (!canEnqueue(c)) throw new TypeErrorCtor('Transform cannot enqueue');
      try { defaultEnqueue(c, chunk); }
      catch (e) { transformErrorWritable(s, e); throw s.readableState.error; }
      const r = c.stream.readerState;
      const canPull = canEnqueue(c) && c.started && ((r !== undefined && r.requests.count > 0) || desired(c) > 0);
      const backpressure = !canPull;
      if (backpressure !== s.backpressure) transformBackpressure(s, backpressure);
    }
    function performTransform(s, chunk) {
      let p;
      if (s.transform === undefined) {
        try { transformEnqueue(s, chunk); return resolved(undefined); }
        catch (e) { return rejected(e); }
      }
      p = invoke(s.transform, s.transformer, chunk, s.controller, 2);
      return chain(p, undefined, function (e) { transformError(s, e); throw e; });
    }
    function transformWrite(s, chunk) {
      if (!s.backpressure) return performTransform(s, chunk);
      const p = newPromise();
      react(s.bpChange, function () {
        const w = s.writableState;
        if (w.status === 'erroring') { rejectPromise(p, w.error); return; }
        react(performTransform(s, chunk), function () { fulfill(p, undefined); }, function (e) { rejectPromise(p, e); });
      }, function (e) { rejectPromise(p, e); });
      return p;
    }
    function transformClose(s) {
      if (s.finish !== undefined) return s.finish;
      const p = newPromise(); s.finish = p;
      const flush = invoke(s.flush, s.transformer, s.controller, undefined, 1); clearTransform(s);
      react(flush, function () {
        const r = s.readableState;
        if (r.status === 'errored') { rejectPromise(p, r.error); return; }
        if (canEnqueue(r.c)) defaultClose(r.c);
        fulfill(p, undefined);
      }, function (e) { transformError(s, e); rejectPromise(p, s.readableState.error); });
      return p;
    }
    function transformCancel(s, reason, fromReadable) {
      if (s.finish !== undefined) return s.finish;
      const p = newPromise(); s.finish = p;
      const opposite = fromReadable ? s.writableState : s.readableState;
      const cancel = invoke(s.cancel, s.transformer, reason, undefined, 1); clearTransform(s);
      react(cancel, function () {
        if (opposite.status === 'errored') { rejectPromise(p, opposite.error); return; }
        if (fromReadable) transformErrorWritable(s, reason); else readableError(opposite, reason);
        fulfill(p, undefined);
      }, function (e) {
        if (fromReadable) transformErrorWritable(s, e); else readableError(opposite, e);
        rejectPromise(p, e);
      });
      return p;
    }
    class TransformStream {
      constructor(transformer = undefined, writableStrategy = undefined, readableStrategy = undefined) {
        const ws = dictionary(writableStrategy), wh = member(ws, 'highWaterMark'), wz = member(ws, 'size');
        const rs = dictionary(readableStrategy), rh = member(rs, 'highWaterMark'), rz = member(rs, 'size');
        if (transformer !== undefined && !object(transformer)) throw new TypeErrorCtor('Transformer must be an object');
        const tr = dictionary(transformer);
        const cancel = callback(tr, 'cancel'), flush = callback(tr, 'flush'), readableType = member(tr, 'readableType');
        const start = callback(tr, 'start'), transform = callback(tr, 'transform'), writableType = member(tr, 'writableType');
        if (readableType !== undefined || writableType !== undefined) throw new RangeErrorCtor('Invalid transform type');
        const writableSize = sizeAlgorithm(wz), writableHWM = hwm(wh, 1);
        const readableSize = sizeAlgorithm(rz), readableHWM = hwm(rh, 0);
        const s = bind(this, {kind: 'transform', readable: undefined, readableState: undefined, writable: undefined, writableState: undefined, controller: undefined,
          transformer: transformer, transform: transform, flush: flush, cancel: cancel, backpressure: true, bpChange: newPromise(), finish: undefined});
        const startPromise = newPromise();
        s.writable = makeWritable({
          start() { return startPromise; },
          write(chunk) { return transformWrite(s, chunk); },
          close() { return transformClose(s); },
          abort(reason) { return transformCancel(s, reason, false); }
        }, {highWaterMark: writableHWM, size: writableSize});
        s.writableState = state(s.writable);
        s.readable = makeReadable({
          start() { return startPromise; },
          pull() { transformBackpressure(s, false); return s.bpChange; },
          cancel(reason) { return transformCancel(s, reason, true); }
        }, {highWaterMark: readableHWM, size: readableSize});
        s.readableState = state(s.readable);
        const controller = create(TransformStreamDefaultController.prototype);
        bind(controller, {kind: 'transformController', stream: s}); s.controller = controller;
        const result = start === undefined ? undefined : call1(start, transformer, controller);
        resolvePromise(startPromise, result);
      }
      get readable() { return state(this, 'transform').readable; }
      get writable() { return state(this, 'transform').writable; }
    }
    class TransformStreamDefaultController {
      constructor() { throw new TypeErrorCtor('Illegal constructor'); }
      get desiredSize() { return desired(state(this, 'transformController').stream.readableState.c); }
      enqueue(chunk = undefined) { transformEnqueue(state(this, 'transformController').stream, chunk); }
      error(reason = undefined) { transformError(state(this, 'transformController').stream, reason); }
      terminate() {
        const s = state(this, 'transformController').stream, c = s.readableState.c;
        if (canEnqueue(c)) defaultClose(c);
        transformErrorWritable(s, new TypeErrorCtor('Transform terminated'));
      }
    }


    // One internal body bridge, exposed only under JAWSM. This is not another
    // stream API: it reuses the same controllers, requests and ownership rules.
    function cancelFetch(input,reason,retire=false) {
      const s=state(input,'readable');
      if(!retire)return readableCancel(s,reason);
      // The document is gone. Discard private read requests without invoking its
      // source, settling its promises or scheduling author reactions.
      s.disturbed=true; s.status='closed';
      const c=s.c;if(c.bytes){clearNode(c.queue);invalidateBYOB(c);clearNode(c.pending)}else clear(c.queue);
      clearReadableAlgorithms(c);
      const r=s.readerState;if(r!==undefined){clear(r.requests);r.stream=undefined;s.reader=undefined;s.readerState=undefined}
    }
    function readFetch(reader,credit=undefined) {
      const r=state(reader);
      if(credit!==undefined && r.kind==='byobReader')return readInto(r,new Uint8(credit),undefined,true);
      return readDefault(r,true);
    }
    function teeFetch(input, clone) { return tee(state(input,'readable'), input, clone); }
    function consumeFetch(input, action) { return streams('consume', input, action, INTERNAL); }
    function streams(operation, input, action, token = undefined) {
      const retainLock=token===INTERNAL;
      if (operation === 'create') {
        if (typeof input !== 'function' || (action !== undefined && typeof action !== 'function')) throw new TypeErrorCtor('Byte source callbacks must be callable');
        return makeReadable({type: 'bytes', autoAllocateChunkSize: 65536,
          pull(controller) {
            const c = state(controller), request = getBYOB(c), view = state(request).view;
            const capacity = bytesOp(5, view);
            return chain(invoke(input, undefined, view, undefined, 1), function (count) {
                if (c.stream.status !== 'readable' || state(request).c !== c) return;
                if (typeof count !== 'number') throw new TypeErrorCtor('Byte count must be a number');
                if (count !== count || count < 0 || count > capacity || count !== floor(count)) throw new RangeErrorCtor('Invalid byte count');
                if (count === 0) byteClose(c);
                respond(c, count, undefined);
                // This controller is private. Completed auto-allocation
                // descriptors have no public observer and need retain no bytes.
                if (c.stream.status === 'closed') clearNode(c.pending);
            });
          },
          cancel: action === undefined ? undefined : function (reason) { return invoke(action, undefined, reason, undefined, 1); }
        }, {highWaterMark: 0});
      }
      if (operation !== 'consume') throw new TypeErrorCtor('Unknown byte bridge operation');
      try {
        const s = state(input, 'readable');
        if (action !== undefined && typeof action !== 'function') throw new TypeErrorCtor('Byte consumer must be callable');
        const byteMode=s.c.bytes && !retainLock;
        const reader = byteMode ? new ReadableStreamBYOBReader(input) : new ReadableStreamDefaultReader(input);
        const r = state(reader), result = newPromise();
        let buffer = byteMode ? new Uint8(65536) : undefined, total = 0, finished = false, failed = false, error;
        function finish() {
          if (finished) return; finished = true; buffer = undefined; if (!retainLock) releaseReader(r);
          if (failed) rejectPromise(result, error); else fulfill(result, total);
        }
        function failure(reason) {
          failed = true; error = reason;
          if (retainLock) finish(); else react(readableCancel(s, reason), finish, finish);
        }
        function next() {
          let p;
          try { p = byteMode ? readInto(r, buffer, undefined, true) : readDefault(r, true); }
          catch (e) { failure(e); return; }
          react(p, function (record) {
            try {
              if (record.done && record.value === undefined) { finish(); return; }
              const info = viewInfo(record.value);
              if (info.C !== Uint8) throw new TypeErrorCtor('Body chunks must be Uint8Array');
              if (!byteMode && bytesOp(3, info.buffer)) throw new TypeErrorCtor('Detached body chunk');
              if (info.length === 0) { if (record.done) finish(); else next(); return; }
              total += info.length;
              react(invoke(action, undefined, record.value, undefined, 1), function () {
                if (record.done) finish();
                else {
                  if (byteMode) buffer = new Uint8(info.buffer);
                  next();
                }
              }, failure);
            } catch (e) { failure(e); }
          }, failure);
        }
        next(); return result;
      } catch (e) { return rejected(e); }
    }
