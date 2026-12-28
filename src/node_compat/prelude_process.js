// Node.js compatibility: the global `process` object.
(function () {
  'use strict';
  const core = __es.node_core;
  const E = core.errors;
  const V = core.validators;
  const EventEmitter = core.EventEmitter;
  const ReflectApply = Reflect.apply;
  const ObjectDefineProperty = Object.defineProperty;
  const ObjectPrototype = Object.prototype;

  const hostEnv = typeof __es.node_env === 'function' ? __es.node_env : null;
  const hostCwd = typeof __es.node_cwd === 'function' ? __es.node_cwd : null;
  const hostArgv = typeof __es.node_argv === 'function' ? __es.node_argv : null;
  const hostHrtime = typeof __es.node_hrtime === 'function' ? __es.node_hrtime : null;
  const hostWriteStd = typeof __es.node_write_std === 'function' ? __es.node_write_std : null;
  const setTickPending = typeof __es.node_set_tick_pending === 'function' ? __es.node_set_tick_pending : null;
  const registerTickDrain = typeof __es.node_register_tick_drain === 'function' ? __es.node_register_tick_drain : null;
  // AsyncLocalStorage frame hooks (mod_async_hooks.js): each tick runs in the
  // frame current when it was queued.
  const getAsyncFrame = typeof __es.node_async_frame_get === 'function' ? __es.node_async_frame_get : null;
  const setAsyncFrame = typeof __es.node_async_frame_set === 'function' ? __es.node_async_frame_set : null;
  // Optional hooks; used when a host provides them.
  const hostExit = typeof __es.node_exit === 'function' ? __es.node_exit : null;
  const hostChdir = typeof __es.node_chdir === 'function' ? __es.node_chdir : null;

  // ---------------------------------------------------------------------------
  // process object: an EventEmitter whose prototype is tagged `process`.
  const processProto = Object.create(EventEmitter.prototype);
  ObjectDefineProperty(processProto, Symbol.toStringTag, {
    value: 'process', writable: false, enumerable: false, configurable: true,
  });
  const process = Object.create(processProto);
  EventEmitter.call(process);

  // ---------------------------------------------------------------------------
  // The stream finish and close ticks carry one or two arguments. Keep
  // those inline, including explicit undefined, and only allocate an array
  // for longer calls. Reuse up to four empty records per process. This
  // covers a response, its socket and the request closing together.
  let freeTicks = null, freeCount = 0;
  let tickHead = null;
  let tickTail = null;
  let draining = false;
  let microtaskDrainScheduled = false;

  function signalTickPending() {
    if (setTickPending !== null) {
      setTickPending(1);
    } else if (!microtaskDrainScheduled) {
      // Without the host hook, drain from a microtask.
      microtaskDrainScheduled = true;
      queueMicrotask(drainFromMicrotask);
    }
  }

  function drainFromMicrotask() {
    microtaskDrainScheduled = false;
    drainTicks();
  }

  function nextTick(callback) {
    V.validateFunction(callback, 'callback');
    if (process._exiting) return;
    const n = arguments.length - 1;
    let a, b;
    if (n === 1) {
      a = arguments[1];
    } else if (n === 2) {
      a = arguments[1];
      b = arguments[2];
    } else if (n > 2) {
      a = new Array(n);
      for (let i = 1; i <= n; i++) a[i - 1] = arguments[i];
    }
    const frame = getAsyncFrame !== null ? getAsyncFrame() : null;
    // Bursts of argument-free ticks can share a frame and one queue
    // record. Bound the array even if each callback enqueues another.
    if (n === 0 && tickTail !== null && tickTail.n === 0 && tickTail.frame === frame &&
        (!tickTail.a || tickTail.a.length < 64)) {
      if (!tickTail.a) { tickTail.a = []; tickTail.b = 0; }
      tickTail.a.push(callback);
      return;
    }
    let tick = freeTicks;
    if (tick === null) {
      tick = { __proto__: null, callback, frame, n, a, b, next: null };
    } else {
      freeCount--;
      freeTicks = tick.next;
      tick.next = null;
      tick.callback = callback;
      tick.frame = frame;
      tick.n = n;
      tick.a = a;
      tick.b = b;
    }
    if (tickTail === null) {
      if (!draining) signalTickPending();
      tickHead = tick;
    } else {
      tickTail.next = tick;
    }
    tickTail = tick;
  }

  // Runs every queued tick, including ticks queued meanwhile. If a callback throws,
  // the remaining ticks stay queued and pending.
  function drainTicks() {
    if (tickHead === null) return false;
    draining = true;
    // Each tick sets its own frame; the drain's frame returns at the end,
    // also when a callback throws.
    const prevFrame = getAsyncFrame !== null ? getAsyncFrame() : null;
    try {
      do {
        const tick = tickHead;
        const callback = tick.callback;
        const n = tick.n;
        if (setAsyncFrame !== null) setAsyncFrame(tick.frame);
        const a = tick.a, b = tick.b;
        if (n === 0 && a && b < a.length) {
          tick.callback = a[b];
          a[b] = undefined;
          tick.b = b + 1;
          callback();
          continue;
        }
        tickHead = tick.next;
        if (tickHead === null) tickTail = null;
        // Unlink and clear the record before running user code. A nested
        // nextTick can reuse it even when the current callback throws.
        if (freeCount < 4) {
          freeCount++;
          tick.next = freeTicks;
          tick.callback = tick.frame = tick.a = tick.b = null;
          freeTicks = tick;
        }
        if (n === 1) callback(a);
        else if (n === 2) callback(a, b);
        else if (n === 0) callback();
        else ReflectApply(callback, undefined, a);
      } while (tickHead !== null);
    } finally {
      if (setAsyncFrame !== null) setAsyncFrame(prevFrame);
      draining = false;
      if (tickHead !== null) signalTickPending();
      else if (setTickPending !== null) setTickPending(0);
    }
    return true;
  }

  if (registerTickDrain !== null) registerTickDrain(drainTicks);

  // ---------------------------------------------------------------------------
  // process.env: loaded from the host on first use.
  const envStore = {};
  let envLoaded = false;

  function defineEnv(key, value) {
    if (key !== '__proto__' && !(key in ObjectPrototype)) {
      envStore[key] = value;
    } else {
      ObjectDefineProperty(envStore, key, { value, writable: true, enumerable: true, configurable: true });
    }
  }

  function loadEnv() {
    envLoaded = true;
    const json = hostEnv !== null ? hostEnv() : null;
    if (typeof json === 'string' && json.length > 0) {
      const pairs = JSON.parse(json);
      for (let i = 0; i < pairs.length; i++) {
        const pair = pairs[i];
        defineEnv(String(pair[0]), String(pair[1]));
      }
    }
    // Once populated, forward read/has/delete/keys/descriptor operations
    // directly to `envStore` inside Wasm without JS trap re-entry. Keeping
    // own `undefined` slots preserves `envHandler`'s compact shape and shadows
    // any properties added to `Object.prototype`.
    envHandler.get = undefined;
    envHandler.has = undefined;
    envHandler.deleteProperty = undefined;
    envHandler.ownKeys = undefined;
    envHandler.getOwnPropertyDescriptor = undefined;
  }

  function ERR_INVALID_OBJECT_DEFINE_PROPERTY(message) {
    return E.makeNodeError(TypeError, 'ERR_INVALID_OBJECT_DEFINE_PROPERTY', message);
  }

  const envHandler = {
    get(target, key) {
      if (!envLoaded) loadEnv();
      return target[key];
    },
    set(target, key, value) {
      if (!envLoaded) loadEnv();
      if (typeof key === 'symbol') throw new TypeError('Cannot convert a Symbol value to a string');
      defineEnv(key, String(value));
      return true;
    },
    has(target, key) {
      if (!envLoaded) loadEnv();
      return key in target;
    },
    deleteProperty(target, key) {
      if (!envLoaded) loadEnv();
      delete target[key];
      return true;
    },
    ownKeys(target) {
      if (!envLoaded) loadEnv();
      return Reflect.ownKeys(target);
    },
    getOwnPropertyDescriptor(target, key) {
      if (!envLoaded) loadEnv();
      return Reflect.getOwnPropertyDescriptor(target, key);
    },
    defineProperty(target, key, desc) {
      if (!envLoaded) loadEnv();
      if ('get' in desc || 'set' in desc) {
        throw ERR_INVALID_OBJECT_DEFINE_PROPERTY("'process.env' does not accept an accessor(getter/setter) descriptor");
      }
      if (!desc.configurable || !desc.writable || !desc.enumerable || !('value' in desc)) {
        throw ERR_INVALID_OBJECT_DEFINE_PROPERTY("'process.env' only accepts a configurable, writable, and enumerable data descriptor");
      }
      if (typeof key === 'symbol') throw new TypeError('Cannot convert a Symbol value to a string');
      defineEnv(key, String(desc.value));
      return true;
    },
  };
  const env = new Proxy(envStore, envHandler);

  // ---------------------------------------------------------------------------
  // cwd / chdir.
  let cwdValue = null;
  function cwd() {
    if (cwdValue === null) {
      const c = hostCwd !== null ? hostCwd() : null;
      cwdValue = typeof c === 'string' && c.length > 0 ? c : '/';
    }
    return cwdValue;
  }

  function resolvePath(base, path) {
    const input = path.charCodeAt(0) === 47 ? path : base + '/' + path;
    const parts = input.split('/');
    const out = [];
    for (let i = 0; i < parts.length; i++) {
      const p = parts[i];
      if (p === '' || p === '.') continue;
      if (p === '..') {
        if (out.length > 0) out.pop();
      } else {
        out.push(p);
      }
    }
    return '/' + out.join('/');
  }

  function chdir(directory) {
    V.validateString(directory, 'directory');
    if (directory.length === 0) {
      const err = new Error("ENOENT: no such file or directory, chdir " + cwd() + " -> ''");
      err.errno = -2;
      err.code = 'ENOENT';
      err.syscall = 'chdir';
      err.path = cwd();
      err.dest = '';
      throw err;
    }
    const next = resolvePath(cwd(), directory);
    if (hostChdir !== null) hostChdir(next);
    cwdValue = next;
  }

  // ---------------------------------------------------------------------------
  // hrtime / uptime.
  function now() {
    if (hostHrtime !== null) return hostHrtime();
    const ms = performance.timeOrigin + performance.now();
    const sec = Math.floor(ms / 1000);
    return [sec, Math.floor((ms - sec * 1000) * 1e6)];
  }

  function hrtime(time) {
    const t = now();
    if (time !== undefined) {
      V.validateArray(time, 'time');
      if (time.length !== 2) throw E.ERR_OUT_OF_RANGE('time', 2, time.length);
      const sec = t[0] - time[0];
      const nsec = t[1] - time[1];
      const borrow = nsec < 0;
      return [borrow ? sec - 1 : sec, borrow ? nsec + 1e9 : nsec];
    }
    return t;
  }
  hrtime.bigint = function bigint() {
    const t = now();
    return BigInt(t[0]) * 1000000000n + BigInt(t[1]);
  };

  const startTime = now();
  function elapsedSeconds() {
    const t = now();
    return (t[0] - startTime[0]) + (t[1] - startTime[1]) / 1e9;
  }
  function uptime() {
    return elapsedSeconds();
  }

  function memoryUsage() {
    return { rss: 0, heapTotal: 0, heapUsed: 0, external: 0, arrayBuffers: 0 };
  }
  memoryUsage.rss = function rss() { return 0; };

  function cpuUsage(prevValue) {
    const user = Math.round(elapsedSeconds() * 1e6);
    if (prevValue !== undefined) {
      V.validateObject(prevValue, 'prevValue');
      V.validateNumber(prevValue.user, 'prevValue.user');
      V.validateNumber(prevValue.system, 'prevValue.system');
      return { user: user - prevValue.user, system: 0 - prevValue.system };
    }
    return { user, system: 0 };
  }

  function resourceUsage() {
    return {
      userCPUTime: Math.round(elapsedSeconds() * 1e6),
      systemCPUTime: 0,
      maxRSS: 0,
      sharedMemorySize: 0,
      unsharedDataSize: 0,
      unsharedStackSize: 0,
      minorPageFault: 0,
      majorPageFault: 0,
      swappedOut: 0,
      fsRead: 0,
      fsWrite: 0,
      ipcSent: 0,
      ipcReceived: 0,
      signalsCount: 0,
      voluntaryContextSwitches: 0,
      involuntaryContextSwitches: 0,
    };
  }

  // ---------------------------------------------------------------------------
  // stdio.
  let textEncoder = null;
  function utf8Bytes(s) {
    return (textEncoder || (textEncoder = new TextEncoder())).encode(s);
  }
  let textDecoder = null;
  function bytesToText(bytes) {
    return (textDecoder || (textDecoder = new TextDecoder())).decode(bytes);
  }

  // Console fallback when the host does not take raw bytes: emit whole lines only.
  const pendingText = ['', '', ''];
  let fallbackFlushScheduled = false;
  function fallbackWrite(fd, text) {
    let pending = pendingText[fd] + text;
    const nl = pending.lastIndexOf('\n');
    if (nl !== -1) {
      const out = pending.slice(0, nl);
      pending = pending.slice(nl + 1);
      if (fd === 2) console.error(out);
      else console.log(out);
    }
    pendingText[fd] = pending;
    if (pending.length > 0 && !fallbackFlushScheduled) {
      fallbackFlushScheduled = true;
      queueMicrotask(flushFallback);
    }
  }
  function flushFallback() {
    fallbackFlushScheduled = false;
    for (let fd = 1; fd <= 2; fd++) {
      const pending = pendingText[fd];
      if (pending.length > 0) {
        pendingText[fd] = '';
        if (fd === 2) console.error(pending);
        else console.log(pending);
      }
    }
  }

  function writeStd(fd, chunk, encoding) {
    let bytes;
    let text;
    if (typeof chunk === 'string') {
      if (encoding === undefined || encoding === null || encoding === 'utf8' || encoding === 'utf-8' || encoding === 'buffer') {
        text = chunk;
        bytes = hostWriteStd !== null ? utf8Bytes(chunk) : null;
      } else {
        bytes = core.Buffer.from(chunk, encoding);
      }
    } else if (core.bufferInternals.isUint8Array(chunk)) {
      bytes = chunk;
    } else if (ArrayBuffer.isView(chunk)) {
      bytes = new Uint8Array(chunk.buffer, chunk.byteOffset, chunk.byteLength);
    } else if (chunk === null) {
      throw E.makeNodeError(TypeError, 'ERR_STREAM_NULL_VALUES', 'May not write null values to stream');
    } else {
      throw E.ERR_INVALID_ARG_TYPE('chunk', ['string', 'Buffer', 'TypedArray', 'DataView'], chunk);
    }
    if (hostWriteStd !== null && bytes !== null && hostWriteStd(fd, bytes) === true) return;
    if (text === undefined) text = bytesToText(bytes);
    fallbackWrite(fd, text);
  }

  class WriteStream extends EventEmitter {
    constructor(fd) {
      super();
      this.fd = fd;
      this._type = 'pipe';
      this._isStdio = true;
      this.isTTY = false;
      this.writable = true;
      this.destroyed = false;
      this.writableEnded = false;
      this.writableFinished = false;
      this.writableLength = 0;
      this.writableHighWaterMark = 16384;
      this.writableObjectMode = false;
      this.writableCorked = 0;
      this.writableNeedDrain = false;
      this._defaultEncoding = 'utf8';
    }

    write(chunk, encoding, cb) {
      if (typeof encoding === 'function') {
        cb = encoding;
        encoding = undefined;
      }
      if (this.writableEnded) {
        const err = E.makeNodeError(Error, 'ERR_STREAM_WRITE_AFTER_END', 'write after end');
        if (typeof cb === 'function') nextTick(cb, err);
        nextTick(() => this.emit('error', err));
        return false;
      }
      writeStd(this.fd, chunk, encoding === undefined ? this._defaultEncoding : encoding);
      if (typeof cb === 'function') nextTick(cb, null);
      return true;
    }

    end(chunk, encoding, cb) {
      if (typeof chunk === 'function') {
        cb = chunk;
        chunk = undefined;
      } else if (typeof encoding === 'function') {
        cb = encoding;
        encoding = undefined;
      }
      if (chunk !== undefined && chunk !== null) this.write(chunk, encoding);
      if (!this.writableEnded) {
        this.writableEnded = true;
        nextTick(() => {
          this.writableFinished = true;
          this.emit('finish');
        });
      }
      if (typeof cb === 'function') nextTick(cb);
      return this;
    }

    cork() { this.writableCorked++; }
    uncork() { if (this.writableCorked > 0) this.writableCorked--; }
    setDefaultEncoding(encoding) {
      if (typeof encoding === 'string') encoding = encoding.toLowerCase();
      if (!core.Buffer.isEncoding(encoding)) {
        throw E.makeNodeError(TypeError, 'ERR_UNKNOWN_ENCODING', 'Unknown encoding: ' + encoding);
      }
      this._defaultEncoding = encoding;
      return this;
    }
    destroy(err) {
      if (err) nextTick(() => this.emit('error', err));
      return this;
    }
    destroySoon() { return this; }
    ref() { return this; }
    unref() { return this; }
    // Non-TTY streams report no color support.
    hasColors() { return false; }
    getColorDepth() { return 1; }
  }

  class ReadStream extends EventEmitter {
    constructor(fd) {
      super();
      this.fd = fd;
      this.isTTY = false;
      this.readable = false;
      this.readableEnded = false;
      this.readableFlowing = null;
      this.destroyed = false;
      this._encoding = null;
    }
    resume() { this.readableFlowing = true; return this; }
    pause() { this.readableFlowing = false; return this; }
    isPaused() { return this.readableFlowing === false; }
    setEncoding(encoding) { this._encoding = encoding; return this; }
    read() { return null; }
    pipe(dest) { return dest; }
    unpipe() { return this; }
    destroy() { this.destroyed = true; return this; }
    ref() { return this; }
    unref() { return this; }
  }

  let stdout, stderr, stdin;
  function lazyStdio(name, create) {
    ObjectDefineProperty(process, name, {
      configurable: true,
      enumerable: false,
      get() {
        const value = create();
        ObjectDefineProperty(process, name, { value, writable: true, configurable: true, enumerable: false });
        return value;
      },
      set(value) {
        ObjectDefineProperty(process, name, { value, writable: true, configurable: true, enumerable: false });
      },
    });
  }
  lazyStdio('stdout', () => stdout || (stdout = new WriteStream(1)));
  lazyStdio('stderr', () => stderr || (stderr = new WriteStream(2)));
  lazyStdio('stdin', () => stdin || (stdin = new ReadStream(0)));

  function writeStderr(text) {
    const s = process.stderr;
    if (s && typeof s.write === 'function') s.write(text);
    else writeStd(2, text, undefined);
  }

  // ---------------------------------------------------------------------------
  // Warnings.
  let traceWarningHelperShown = false;

  function onWarning(warning) {
    if (!(warning instanceof Error)) return;
    const isDeprecation = warning.name === 'DeprecationWarning';
    if (isDeprecation && process.noDeprecation) return;
    if (process.noProcessWarnings) return;
    if (env.NODE_NO_WARNINGS === '1') return;
    const trace = process.traceProcessWarnings || (isDeprecation && process.traceDeprecation);
    let msg = '(' + process.release.name + ':' + process.pid + ') ';
    if (warning.code) msg += '[' + warning.code + '] ';
    if (trace && warning.stack) msg += warning.stack;
    else msg += typeof warning.toString === 'function' ? warning.toString() : Error.prototype.toString.call(warning);
    if (typeof warning.detail === 'string') msg += '\n' + warning.detail;
    if (!trace && !traceWarningHelperShown) {
      const flag = isDeprecation ? '--trace-deprecation' : '--trace-warnings';
      msg += '\n(Use `node ' + flag + ' ...` to show where the warning was created)';
      traceWarningHelperShown = true;
    }
    writeStderr(msg + '\n');
  }

  function createWarningObject(warning, type, code, ctor, detail) {
    const warningErr = new Error(warning);
    warningErr.name = String(type || 'Warning');
    if (code !== undefined) warningErr.code = code;
    if (detail !== undefined) warningErr.detail = detail;
    if (typeof Error.captureStackTrace === 'function') Error.captureStackTrace(warningErr, ctor || emitWarning);
    return warningErr;
  }

  function doEmitWarning(warning) {
    process.emit('warning', warning);
  }

  function emitWarning(warning, type, code, ctor) {
    let detail;
    if (type !== null && typeof type === 'object' && !Array.isArray(type)) {
      ctor = type.ctor;
      code = type.code;
      if (typeof type.detail === 'string') detail = type.detail;
      type = type.type || 'Warning';
    } else if (typeof type === 'function') {
      ctor = type;
      code = undefined;
      type = 'Warning';
    }
    if (type !== undefined) V.validateString(type, 'type');
    if (typeof code === 'function') {
      ctor = code;
      code = undefined;
    } else if (code !== undefined) {
      V.validateString(code, 'code');
    }
    if (typeof warning === 'string') {
      warning = createWarningObject(warning, type, code, ctor, detail);
    } else if (!(warning instanceof Error)) {
      throw E.ERR_INVALID_ARG_TYPE('warning', ['Error', 'string'], warning);
    }
    if (warning.name === 'DeprecationWarning') {
      if (process.noDeprecation) return;
      if (process.throwDeprecation) throw warning;
    }
    nextTick(doEmitWarning, warning);
  }

  // ---------------------------------------------------------------------------
  // exit / kill.
  const kProcessExit = Symbol.for('offscript.node.processExit');

  function toExitCode(code) {
    if (code === undefined || code === null) return 0;
    const n = +code;
    return Number.isInteger(n) ? n : 0;
  }

  function validateExitCode(code) {
    if (code === undefined || code === null) return;
    if (typeof code === 'string' && code !== '' && Number.isInteger(+code)) return;
    V.validateInteger(code, 'code');
  }

  function flushStdio() {
    if (fallbackFlushScheduled) flushFallback();
  }

  // Emits 'exit' once and returns the final exit code. Hosts may call this at shutdown.
  function emitProcessExit(code) {
    if (code !== undefined) process.exitCode = code;
    if (!process._exiting) {
      process._exiting = true;
      process.emit('exit', toExitCode(process.exitCode));
    }
    flushStdio();
    return toExitCode(process.exitCode);
  }

  function reallyExit(code) {
    const finalCode = toExitCode(code);
    flushStdio();
    if (hostExit !== null) hostExit(finalCode);
    const err = new Error('process.exit(' + finalCode + ')');
    err.name = 'ProcessExit';
    err.exitCode = finalCode;
    err[kProcessExit] = true;
    throw err;
  }

  function exit(code) {
    validateExitCode(code);
    if (code !== undefined) process.exitCode = code;
    const finalCode = emitProcessExit();
    process.reallyExit(finalCode);
  }

  function abort() {
    process.reallyExit(134);
  }

  const signals = {
    SIGHUP: 1, SIGINT: 2, SIGQUIT: 3, SIGILL: 4, SIGTRAP: 5, SIGABRT: 6, SIGBUS: 7, SIGFPE: 8, SIGKILL: 9,
    SIGUSR1: 10, SIGSEGV: 11, SIGUSR2: 12, SIGPIPE: 13, SIGALRM: 14, SIGTERM: 15, SIGCHLD: 17, SIGCONT: 18,
    SIGSTOP: 19, SIGTSTP: 20, SIGTTIN: 21, SIGTTOU: 22, SIGURG: 23, SIGXCPU: 24, SIGXFSZ: 25, SIGVTALRM: 26,
    SIGPROF: 27, SIGWINCH: 28, SIGIO: 29, SIGPWR: 30, SIGSYS: 31,
  };

  function kill(pid, sig) {
    if (pid != (pid | 0)) throw E.ERR_INVALID_ARG_TYPE('pid', 'number', pid);
    let name;
    let num;
    if (sig === undefined) sig = 'SIGTERM';
    if (typeof sig === 'number') {
      num = sig;
      for (const key in signals) if (signals[key] === sig) { name = key; break; }
      if (name === undefined && sig !== 0) {
        throw E.makeNodeError(TypeError, 'ERR_UNKNOWN_SIGNAL', 'Unknown signal: ' + sig);
      }
    } else {
      name = String(sig);
      num = signals[name];
      if (num === undefined) throw E.makeNodeError(TypeError, 'ERR_UNKNOWN_SIGNAL', 'Unknown signal: ' + sig);
    }
    if (pid == process.pid || pid == 0 || pid == -1) {
      if (num === 0) return true;
      if (process.listenerCount(name) > 0) {
        nextTick(() => process.emit(name, name));
        return true;
      }
      process.reallyExit(128 + num);
    }
    const err = new Error('kill ESRCH');
    err.errno = -3;
    err.code = 'ESRCH';
    err.syscall = 'kill';
    throw err;
  }

  // /^[0-7]+$/ without a RegExp (see isClassName in prelude_events.js).
  function isOctal(text) {
    if (text.length === 0) return false;
    for (let i = 0; i < text.length; i++) {
      const c = text.charCodeAt(i);
      if (c < 48 || c > 55) return false;
    }
    return true;
  }

  let umaskValue = 0o22;
  function umask(mask) {
    const old = umaskValue;
    if (mask !== undefined) {
      if (typeof mask === 'string') {
        if (!isOctal(mask)) throw E.ERR_INVALID_ARG_VALUE('mask', mask, 'must be a 32-bit unsigned integer or an octal string');
        mask = parseInt(mask, 8);
      }
      V.validateInteger(mask, 'mask', 0, 0xffffffff);
      umaskValue = mask & 0o777;
    }
    return old;
  }

  function binding(name) {
    const err = new Error('No such module: ' + name);
    err.code = 'ERR_INVALID_MODULE';
    throw err;
  }

  function dlopen(module, filename) {
    throw E.makeNodeError(Error, 'ERR_DLOPEN_FAILED', 'Cannot load native addon: ' + filename);
  }

  const BUILTIN_NAMES = new Set([
    'assert', 'assert/strict', 'async_hooks', 'buffer', 'child_process', 'console', 'constants', 'crypto',
    'diagnostics_channel', 'dns', 'dns/promises', 'events', 'fs', 'fs/promises',
    'http', 'http2', 'https', 'inspector', 'module', 'net', 'os', 'path', 'path/posix', 'path/win32',
    'perf_hooks', 'process', 'punycode', 'querystring', 'readline', 'readline/promises',
    'stream', 'stream/consumers',
    'stream/promises', 'stream/web', 'string_decoder', 'timers', 'timers/promises',
    'tls', 'tty', 'url', 'util', 'util/types', 'v8', 'vm', 'worker_threads', 'zlib',
  ]);

  function getBuiltinModule(id) {
    V.validateString(id, 'id');
    const bare = id.startsWith('node:') ? id.slice(5) : id;
    if (!BUILTIN_NAMES.has(bare)) return undefined;
    if (bare === 'process') return process;
    if (bare === 'events') return core.events;
    if (bare === 'buffer') return core.buffer;
    if (typeof core.getBuiltinModule === 'function') return core.getBuiltinModule(bare);
    if (core.loadedBuiltins && bare in core.loadedBuiltins) return core.loadedBuiltins[bare];
    if (typeof __es.module_host === 'function') {
      try {
        const ns = __es.module_host(3, 'node:' + bare);
        const mod = ns && ns.default !== undefined ? ns.default : ns;
        (core.loadedBuiltins || (core.loadedBuiltins = Object.create(null)))[bare] = mod;
        return mod;
      } catch {
        return undefined;
      }
    }
    return undefined;
  }

  let uncaughtCaptureCallback = null;

  // ---------------------------------------------------------------------------
  // Assemble.
  const methods = {
    nextTick, cwd, chdir, hrtime, uptime, memoryUsage, cpuUsage, resourceUsage, emitWarning, exit,
    reallyExit, abort, kill, umask, binding, _linkedBinding: binding, dlopen, getBuiltinModule,
    setUncaughtExceptionCaptureCallback(fn) {
      if (fn !== null) V.validateFunction(fn, 'fn');
      uncaughtCaptureCallback = fn;
    },
    hasUncaughtExceptionCaptureCallback() { return uncaughtCaptureCallback !== null; },
    setSourceMapsEnabled() {},
    getActiveResourcesInfo() { return []; },
    constrainedMemory() { return 0; },
    availableMemory() { return 0; },
    getuid() { return 0; },
    geteuid() { return 0; },
    getgid() { return 0; },
    getegid() { return 0; },
    getgroups() { return [0]; },
    openStdin() { return process.stdin; },
    ref() {},
    unref() {},
    threadCpuUsage() { return { user: 0, system: 0 }; },
    loadEnvFile(path = '.env') {
      const fs = getBuiltinModule('fs');
      const util = getBuiltinModule('util');
      if (!fs || !util) throw E.makeNodeError(Error, 'ERR_NOT_IMPLEMENTED', 'process.loadEnvFile requires fs and util');
      const text = fs.readFileSync(path, 'utf8');
      const parsed = util.parseEnv(text);
      const keys = Object.keys(parsed);
      for (let i = 0; i < keys.length; i++) {
        const k = keys[i];
        if (!(k in process.env)) process.env[k] = parsed[k];
      }
    },
  };
  const methodNames = Object.keys(methods);
  for (let i = 0; i < methodNames.length; i++) {
    const name = methodNames[i];
    ObjectDefineProperty(process, name, { value: methods[name], writable: true, enumerable: true, configurable: true });
  }

  process.title = 'offscript';
  process.version = 'v22.0.0';
  process.versions = {
    node: '22.0.0', v8: '0.0.0', uv: '0.0.0', zlib: '1.3.1', brotli: '1.1.0', openssl: '3.0.0', offscript: '0.1.0',
  };
  process.arch = 'x64';
  process.platform = 'linux';
  process.release = { name: 'node' };
  // A host that forwards its command line (the CLI's run, standalone
  // executables) gives [execPath, scriptPath, ...args], read on first use;
  // others keep the defaults of a script run with no arguments.
  let hostArgs;
  function loadArgs() {
    if (hostArgs === undefined) {
      const json = hostArgv !== null ? hostArgv() : null;
      hostArgs = typeof json === 'string' && json.length > 0 ? JSON.parse(json) : null;
    }
    return hostArgs;
  }
  function defineHostValue(name, compute) {
    const settle = (value) => ObjectDefineProperty(process, name, {
      value, writable: true, enumerable: true, configurable: true,
    });
    ObjectDefineProperty(process, name, {
      get() { const value = compute(); settle(value); return value; },
      set(value) { settle(value); },
      enumerable: true, configurable: true,
    });
  }
  defineHostValue('argv', () => loadArgs() || ['node']);
  defineHostValue('argv0', () => (loadArgs() || [])[0] || 'node');
  process.execArgv = [];
  defineHostValue('execPath', () => (loadArgs() || [])[0] || '/usr/bin/node');
  process.pid = 1;
  process.ppid = 0;
  process.exitCode = undefined;
  process.config = { target_defaults: {}, variables: {} };
  process.features = {
    inspector: false, debug: false, uv: false, ipv6: true, tls_alpn: true, tls_sni: true, tls_ocsp: false, tls: true,
    cached_builtins: true, require_module: false, typescript: false,
  };
  process.env = env;
  process.allowedNodeEnvironmentFlags = new Set();
  process.noDeprecation = false;
  process.throwDeprecation = false;
  process.traceDeprecation = false;
  process.moduleLoadList = [];
  process.domain = null;
  process.debugPort = 9229;
  process.sourceMapsEnabled = false;
  process._exiting = false;
  process.sourceMapsEnabled = false;

  // Node installs its default warning printer as an ordinary listener.
  process.on('warning', onWarning);

  // V8 Error.prepareStackTrace support for packages like depd / express / callsite.
  // Zero overhead when Error.prepareStackTrace is not a function; zero RegExp literals.
  if (typeof Error.captureStackTrace === 'function') {
    const origCaptureStackTrace = Error.captureStackTrace;
    let preparingStack = false;

    function parseLocation(loc) {
      let file = loc;
      let line = null;
      let col = null;
      const lastColon = loc.lastIndexOf(':');
      if (lastColon > 0) {
        const colNum = Number(loc.slice(lastColon + 1));
        if (Number.isInteger(colNum) && colNum >= 0) {
          const prevColon = loc.lastIndexOf(':', lastColon - 1);
          if (prevColon > 0) {
            const lineNum = Number(loc.slice(prevColon + 1, lastColon));
            if (Number.isInteger(lineNum) && lineNum >= 0) {
              file = loc.slice(0, prevColon);
              line = lineNum;
              col = colNum;
            }
          }
        }
      }
      return { file, line, col };
    }

    function makeCallSite(rawLine) {
      let body = rawLine.trim();
      if (body.startsWith('at ')) body = body.slice(3);
      let isAsync = false;
      if (body.startsWith('async ')) {
        isAsync = true;
        body = body.slice(6);
      }
      let isCtor = false;
      if (body.startsWith('new ')) {
        isCtor = true;
        body = body.slice(4);
      }
      let fnName = null;
      let loc = body;
      const openParen = body.indexOf(' (');
      if (openParen !== -1 && body.endsWith(')')) {
        fnName = body.slice(0, openParen);
        loc = body.slice(openParen + 2, -1);
      }
      const { file, line, col } = parseLocation(loc);
      let typeName = null;
      let methodName = null;
      if (fnName !== null) {
        const dot = fnName.lastIndexOf('.');
        if (dot > 0) {
          typeName = fnName.slice(0, dot);
          methodName = fnName.slice(dot + 1);
        }
      }
      const isNative = loc === 'native' || file === '<native>';
      return {
        getThis() { return undefined; },
        getTypeName() { return typeName; },
        getFunction() { return undefined; },
        getFunctionName() { return fnName; },
        getMethodName() { return methodName; },
        getFileName() { return file || null; },
        getScriptNameOrSourceURL() { return file || null; },
        getLineNumber() { return line; },
        getColumnNumber() { return col; },
        getEvalOrigin() { return undefined; },
        isToplevel() { return typeName === null; },
        isEval() { return false; },
        isNative() { return isNative; },
        isConstructor() { return isCtor; },
        isAsync() { return isAsync; },
        isPromiseAll() { return false; },
        getPromiseIndex() { return null; },
        toString() { return body; },
      };
    }

    function parseCallSites(rawStack) {
      if (typeof rawStack !== 'string' || rawStack.length === 0) return [];
      const lines = rawStack.split('\n');
      const sites = [];
      for (let i = 0; i < lines.length; i++) {
        if (lines[i].startsWith('    at ')) {
          sites.push(makeCallSite(lines[i]));
        }
      }
      return sites;
    }

    Error.captureStackTrace = function captureStackTrace(targetObject, constructorOpt) {
      origCaptureStackTrace.call(Error, targetObject, constructorOpt || captureStackTrace);
      const prep = Error.prepareStackTrace;
      if (typeof prep === 'function' && !preparingStack && targetObject !== null && (typeof targetObject === 'object' || typeof targetObject === 'function')) {
        const raw = targetObject.stack;
        const sites = parseCallSites(raw);
        preparingStack = true;
        try {
          const formatted = prep(targetObject, sites);
          ObjectDefineProperty(targetObject, 'stack', {
            value: formatted,
            writable: true,
            enumerable: false,
            configurable: true,
          });
        } finally {
          preparingStack = false;
        }
      }
    };
  }

  Object.defineProperty(globalThis, 'process', { value: process, writable: true, enumerable: false, configurable: true });
  core.process = process;
  core.emitProcessExit = emitProcessExit;
  core.kProcessExit = kProcessExit;

  // Node 22+ exposes a global WebSocket class (checked eagerly by SDKs like
  // @supabase/supabase-js when process.versions.node >= 22).
  if (typeof globalThis.WebSocket === 'undefined' && typeof EventTarget === 'function') {
    class NodeWebSocket extends EventTarget {
      constructor(url, protocols) {
        super();
        const parsed = new URL(String(url));
        if (parsed.protocol === 'http:') parsed.protocol = 'ws:';
        else if (parsed.protocol === 'https:') parsed.protocol = 'wss:';
        if (parsed.protocol !== 'ws:' && parsed.protocol !== 'wss:') {
          throw new SyntaxError(`The URL's scheme must be either 'ws' or 'wss'. '${parsed.protocol}' is not allowed.`);
        }
        this._url = parsed.href;
        this._readyState = 0; // CONNECTING
        this._bufferedAmount = 0;
        this._extensions = '';
        this._protocol = Array.isArray(protocols) ? (protocols[0] || '') : (typeof protocols === 'string' ? protocols : '');
        this._binaryType = 'blob';
        this.onopen = null;
        this.onmessage = null;
        this.onerror = null;
        this.onclose = null;
        nextTick(() => {
          if (this._readyState !== 0) return;
          this._readyState = 3; // CLOSED
          const errEv = new Event('error');
          if (typeof this.onerror === 'function') this.onerror(errEv);
          this.dispatchEvent(errEv);
          const closeEv = Object.assign(new Event('close'), {
            code: 1006,
            reason: 'WebSocket transport not configured',
            wasClean: false,
          });
          if (typeof this.onclose === 'function') this.onclose(closeEv);
          this.dispatchEvent(closeEv);
        });
      }
      get url() { return this._url; }
      get readyState() { return this._readyState; }
      get bufferedAmount() { return this._bufferedAmount; }
      get extensions() { return this._extensions; }
      get protocol() { return this._protocol; }
      get binaryType() { return this._binaryType; }
      set binaryType(v) {
        if (v === 'blob' || v === 'arraybuffer') this._binaryType = v;
      }
      send(_data) {
        if (this._readyState === 0) {
          throw new DOMException('WebSocket is still in CONNECTING state.', 'InvalidStateError');
        }
      }
      close(code = 1000, reason = '') {
        if (this._readyState >= 2) return;
        this._readyState = 2;
        nextTick(() => {
          if (this._readyState === 3) return;
          this._readyState = 3;
          const closeEv = Object.assign(new Event('close'), {
            code: Number(code) || 1000,
            reason: String(reason || ''),
            wasClean: true,
          });
          if (typeof this.onclose === 'function') this.onclose(closeEv);
          this.dispatchEvent(closeEv);
        });
      }
    }
    NodeWebSocket.CONNECTING = NodeWebSocket.prototype.CONNECTING = 0;
    NodeWebSocket.OPEN = NodeWebSocket.prototype.OPEN = 1;
    NodeWebSocket.CLOSING = NodeWebSocket.prototype.CLOSING = 2;
    NodeWebSocket.CLOSED = NodeWebSocket.prototype.CLOSED = 3;
    Object.defineProperty(globalThis, 'WebSocket', {
      value: NodeWebSocket,
      writable: true,
      enumerable: false,
      configurable: true,
    });
  }
})();
