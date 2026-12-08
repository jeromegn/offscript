// node:tty — TTY detection and stream classes for sandboxed runtimes.
// Zero RegExp literals (runtime source rule).
import { Socket } from 'node:net';

const nextTick = __es.node_core.process.nextTick;

export function isatty(_fd) {
  return false;
}

export class ReadStream extends Socket {
  constructor(fd, options) {
    super(options);
    this.fd = fd;
    this.isTTY = true;
    this.isRaw = false;
  }

  setRawMode(flag) {
    this.isRaw = Boolean(flag);
    return this;
  }
}

export class WriteStream extends Socket {
  constructor(fd) {
    super();
    this.fd = fd;
    this.isTTY = true;
    this.columns = 80;
    this.rows = 24;
  }

  getColorDepth(_env) {
    return 1;
  }

  hasColors(count, _env) {
    if (count === undefined) return false;
    return Number(count) <= 2;
  }

  getWindowSize() {
    return [this.columns, this.rows];
  }

  clearLine(_dir, callback) {
    if (typeof callback === 'function') nextTick(callback);
    return true;
  }

  clearScreenDown(callback) {
    if (typeof callback === 'function') nextTick(callback);
    return true;
  }

  cursorTo(_x, y, callback) {
    const cb = typeof y === 'function' ? y : callback;
    if (typeof cb === 'function') nextTick(cb);
    return true;
  }

  moveCursor(_dx, _dy, callback) {
    if (typeof callback === 'function') nextTick(callback);
    return true;
  }
}

const ttyExports = {
  isatty,
  ReadStream,
  WriteStream,
};

export default ttyExports;
