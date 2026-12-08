// node:readline — streaming line-by-line interface over Readable streams.
// Zero RegExp literals (runtime source rule).
import { EventEmitter } from 'node:events';

const core = __es.node_core;
const nextTick = core.process.nextTick;
const { makeNodeError, ERR_INVALID_ARG_TYPE } = core.errors;

export class Interface extends EventEmitter {
  constructor(inputOrOptions, output, completer, terminal) {
    super();
    let input;
    let prompt = '> ';
    let signal = null;
    if (
      inputOrOptions &&
      typeof inputOrOptions === 'object' &&
      typeof inputOrOptions.on !== 'function' &&
      'input' in inputOrOptions
    ) {
      input = inputOrOptions.input;
      output = inputOrOptions.output;
      completer = inputOrOptions.completer;
      terminal = inputOrOptions.terminal;
      if (typeof inputOrOptions.prompt === 'string') prompt = inputOrOptions.prompt;
      signal = inputOrOptions.signal || null;
    } else {
      input = inputOrOptions;
    }

    this.input = input || null;
    this.output = output || null;
    this.completer = completer || null;
    this.terminal = Boolean(terminal);
    this.line = '';
    this.cursor = 0;
    this._prompt = prompt;
    this.closed = false;
    this.paused = false;
    this._buf = '';
    this._pendingQuestions = [];
    this._onData = null;
    this._onEnd = null;
    this._onError = null;
    this._onClose = null;
    this._signal = signal;
    this._onAbort = null;

    if (signal) {
      if (signal.aborted) {
        nextTick(() => this.close());
      } else if (typeof signal.addEventListener === 'function') {
        this._onAbort = () => this.close();
        signal.addEventListener('abort', this._onAbort, { once: true });
      }
    }

    if (this.input && typeof this.input.on === 'function') {
      this._onData = (chunk) => {
        if (this.closed) return;
        const text = typeof chunk === 'string'
          ? chunk
          : (chunk && typeof chunk.toString === 'function' ? chunk.toString('utf8') : String(chunk));
        this._feed(text);
      };
      this._onEnd = () => {
        if (this.closed) return;
        if (this._buf.length > 0) {
          const tail = this._buf;
          this._buf = '';
          this._emitLine(tail);
        }
        this.close();
      };
      this._onError = (err) => {
        this.emit('error', err);
      };
      this._onClose = () => {
        this.close();
      };
      this.input.on('data', this._onData);
      this.input.on('end', this._onEnd);
      this.input.on('error', this._onError);
      this.input.on('close', this._onClose);
    }
  }

  _feed(text) {
    let data = this._buf + text;
    let start = 0;
    const len = data.length;
    for (let i = 0; i < len; i++) {
      if (this.closed) {
        this._buf = '';
        return;
      }
      const c = data.charCodeAt(i);
      if (c === 10 /* \n */) {
        const end = i > start && data.charCodeAt(i - 1) === 13 ? i - 1 : i;
        this._emitLine(data.slice(start, end));
        start = i + 1;
      } else if (c === 13 /* \r */) {
        if (i + 1 < len) {
          if (data.charCodeAt(i + 1) === 10) {
            this._emitLine(data.slice(start, i));
            i++;
            start = i + 1;
          } else {
            this._emitLine(data.slice(start, i));
            start = i + 1;
          }
        } else {
          // Wait for next chunk in case \n follows \r.
          break;
        }
      }
    }
    this._buf = start < len ? data.slice(start) : '';
  }

  _emitLine(line) {
    this.line = line;
    if (this._pendingQuestions.length > 0) {
      const cb = this._pendingQuestions.shift();
      cb(line);
      return;
    }
    this.emit('line', line);
  }

  setPrompt(prompt) {
    this._prompt = String(prompt);
  }

  getPrompt() {
    return this._prompt;
  }

  prompt(_preserveCursor) {
    if (this.closed) return;
    if (this.output && typeof this.output.write === 'function' && this._prompt.length > 0) {
      this.output.write(this._prompt);
    }
  }

  question(query, optionsOrCb, maybeCb) {
    let cb = typeof optionsOrCb === 'function' ? optionsOrCb : maybeCb;
    let opts = typeof optionsOrCb === 'object' && optionsOrCb !== null ? optionsOrCb : null;
    if (typeof cb !== 'function') {
      throw ERR_INVALID_ARG_TYPE('cb', 'function', cb);
    }
    if (this.closed) {
      throw makeNodeError(Error, 'ERR_USE_AFTER_CLOSE', 'readline was closed');
    }
    if (opts && opts.signal && opts.signal.aborted) {
      return;
    }
    if (this.output && typeof this.output.write === 'function' && query) {
      this.output.write(String(query));
    }
    this._pendingQuestions.push(cb);
  }

  pause() {
    if (this.paused) return this;
    this.paused = true;
    if (this.input && typeof this.input.pause === 'function') this.input.pause();
    this.emit('pause');
    return this;
  }

  resume() {
    if (!this.paused) return this;
    this.paused = false;
    if (this.input && typeof this.input.resume === 'function') this.input.resume();
    this.emit('resume');
    return this;
  }

  write(data, _key) {
    if (this.closed) throw makeNodeError(Error, 'ERR_USE_AFTER_CLOSE', 'readline was closed');
    if (typeof data === 'string' && data.length > 0) this._feed(data);
  }

  close() {
    if (this.closed) return;
    this.closed = true;
    this._buf = '';
    this._pendingQuestions.length = 0;
    if (this._signal && this._onAbort && typeof this._signal.removeEventListener === 'function') {
      this._signal.removeEventListener('abort', this._onAbort);
    }
    this._signal = null;
    this._onAbort = null;
    if (this.input && typeof this.input.removeListener === 'function') {
      if (this._onData) this.input.removeListener('data', this._onData);
      if (this._onEnd) this.input.removeListener('end', this._onEnd);
      if (this._onError) this.input.removeListener('error', this._onError);
      if (this._onClose) this.input.removeListener('close', this._onClose);
    }
    this.emit('close');
  }

  [Symbol.dispose]() {
    this.close();
  }

  async *[Symbol.asyncIterator]() {
    const queue = [];
    let waiting = null;
    let done = this.closed;
    let err = null;

    const wake = () => {
      if (waiting) {
        const fn = waiting;
        waiting = null;
        fn();
      }
    };
    const onLine = (line) => {
      queue.push(line);
      wake();
    };
    const onClose = () => {
      done = true;
      wake();
    };
    const onError = (e) => {
      err = e;
      done = true;
      wake();
    };
    this.on('line', onLine);
    this.once('close', onClose);
    this.once('error', onError);
    try {
      while (true) {
        while (queue.length > 0) {
          yield queue.shift();
        }
        if (err !== null) throw err;
        if (done) return;
        await new Promise((resolve) => { waiting = resolve; });
      }
    } finally {
      this.removeListener('line', onLine);
      this.removeListener('close', onClose);
      this.removeListener('error', onError);
    }
  }
}

export function createInterface(inputOrOptions, output, completer, terminal) {
  return new Interface(inputOrOptions, output, completer, terminal);
}

export function clearLine(_stream, _dir, callback) {
  if (typeof callback === 'function') nextTick(callback);
  return true;
}

export function clearScreenDown(_stream, callback) {
  if (typeof callback === 'function') nextTick(callback);
  return true;
}

export function cursorTo(_stream, _x, y, callback) {
  const cb = typeof y === 'function' ? y : callback;
  if (typeof cb === 'function') nextTick(cb);
  return true;
}

export function moveCursor(_stream, _dx, _dy, callback) {
  if (typeof callback === 'function') nextTick(callback);
  return true;
}

export function emitKeypressEvents(_stream, _iface) {}

export class Readline {
  constructor(stream) {
    this._stream = stream;
  }
  clearLine(_dir) { return this; }
  clearScreenDown() { return this; }
  cursorTo(_x, _y) { return this; }
  moveCursor(_dx, _dy) { return this; }
  rollback() { return this; }
  async commit() {}
}

class PromisesInterface extends Interface {
  question(query, options) {
    return new Promise((resolve, reject) => {
      const signal = options && typeof options === 'object' ? options.signal : null;
      if (signal && signal.aborted) {
        reject(new core.AbortError());
        return;
      }
      const onAbort = () => reject(new core.AbortError());
      if (signal && typeof signal.addEventListener === 'function') {
        signal.addEventListener('abort', onAbort, { once: true });
      }
      super.question(query, options || {}, (answer) => {
        if (signal && typeof signal.removeEventListener === 'function') {
          signal.removeEventListener('abort', onAbort);
        }
        resolve(answer);
      });
    });
  }
}

export const promises = {
  Interface: PromisesInterface,
  Readline,
  createInterface(inputOrOptions, output, completer, terminal) {
    return new PromisesInterface(inputOrOptions, output, completer, terminal);
  },
};

const readlineExports = {
  Interface,
  Readline,
  createInterface,
  clearLine,
  clearScreenDown,
  cursorTo,
  moveCursor,
  emitKeypressEvents,
  promises,
};

export default readlineExports;
