// node:console — Node.js Console class and module exports.
// Zero RegExp literals (runtime source rule).
import { format, formatWithOptions, inspect } from 'node:util';

const core = __es.node_core;
const { ERR_CONSOLE_WRITABLE_STREAM } = core.errors;

function makeWritableStreamError(name) {
  if (typeof ERR_CONSOLE_WRITABLE_STREAM === 'function') {
    return ERR_CONSOLE_WRITABLE_STREAM(name);
  }
  const err = new TypeError(`Console expects a writable stream instance for ${name}`);
  err.code = 'ERR_CONSOLE_WRITABLE_STREAM';
  return err;
}

export class Console {
  constructor(stdoutOrOptions, stderr, ignoreErrors = true) {
    let stdout;
    let colorMode = 'auto';
    let inspectOptions = undefined;
    let groupIndentation = 2;

    if (
      stdoutOrOptions &&
      typeof stdoutOrOptions === 'object' &&
      typeof stdoutOrOptions.write !== 'function' &&
      'stdout' in stdoutOrOptions
    ) {
      stdout = stdoutOrOptions.stdout;
      stderr = stdoutOrOptions.stderr;
      ignoreErrors = stdoutOrOptions.ignoreErrors !== undefined ? Boolean(stdoutOrOptions.ignoreErrors) : true;
      colorMode = stdoutOrOptions.colorMode !== undefined ? stdoutOrOptions.colorMode : 'auto';
      inspectOptions = stdoutOrOptions.inspectOptions;
      if (typeof stdoutOrOptions.groupIndentation === 'number') {
        groupIndentation = stdoutOrOptions.groupIndentation;
      }
    } else {
      stdout = stdoutOrOptions;
    }

    if (!stdout || typeof stdout.write !== 'function') {
      throw makeWritableStreamError('stdout');
    }
    if (!stderr) stderr = stdout;
    if (typeof stderr.write !== 'function') {
      throw makeWritableStreamError('stderr');
    }

    this._stdout = stdout;
    this._stderr = stderr;
    this._ignoreErrors = Boolean(ignoreErrors);
    this._colorMode = colorMode;
    this._inspectOptions = inspectOptions;
    this._groupIndentation = groupIndentation;
    this._indent = '';
    this._times = new Map();
    this._counts = new Map();
  }

  _write(stream, text) {
    const out = this._indent.length > 0
      ? this._indent + text.replaceAll('\n', '\n' + this._indent) + '\n'
      : text + '\n';
    try {
      stream.write(out);
    } catch (err) {
      if (!this._ignoreErrors) throw err;
    }
  }

  _format(args) {
    if (this._inspectOptions) {
      return formatWithOptions(this._inspectOptions, ...args);
    }
    return format(...args);
  }

  log(...args) {
    this._write(this._stdout, this._format(args));
  }

  info(...args) {
    this._write(this._stdout, this._format(args));
  }

  debug(...args) {
    this._write(this._stdout, this._format(args));
  }

  warn(...args) {
    this._write(this._stderr, this._format(args));
  }

  error(...args) {
    this._write(this._stderr, this._format(args));
  }

  dir(object, options) {
    const opts = Object.assign({ customInspect: false }, this._inspectOptions, options);
    this._write(this._stdout, inspect(object, opts));
  }

  dirxml(...args) {
    this.log(...args);
  }

  trace(...args) {
    const err = { name: 'Trace', message: this._format(args) };
    if (typeof Error.captureStackTrace === 'function') {
      Error.captureStackTrace(err, this.trace);
    }
    const stack = err.stack || (`Trace${err.message ? ': ' + err.message : ''}`);
    this._write(this._stderr, stack);
  }

  assert(expression, ...args) {
    if (!expression) {
      const msg = args.length > 0 ? this._format(args) : '';
      this._write(this._stderr, msg ? `Assertion failed: ${msg}` : 'Assertion failed');
    }
  }

  clear() {}

  count(label = 'default') {
    const k = String(label);
    const n = (this._counts.get(k) || 0) + 1;
    this._counts.set(k, n);
    this._write(this._stdout, `${k}: ${n}`);
  }

  countReset(label = 'default') {
    const k = String(label);
    if (!this._counts.has(k)) {
      this._write(this._stderr, `Count for '${k}' does not exist`);
      return;
    }
    this._counts.delete(k);
  }

  group(...args) {
    if (args.length > 0) this.log(...args);
    this._indent += ' '.repeat(this._groupIndentation);
  }

  groupCollapsed(...args) {
    this.group(...args);
  }

  groupEnd() {
    if (this._indent.length >= this._groupIndentation) {
      this._indent = this._indent.slice(0, this._indent.length - this._groupIndentation);
    } else {
      this._indent = '';
    }
  }

  time(label = 'default') {
    const k = String(label);
    if (this._times.has(k)) {
      this._write(this._stderr, `Warning: Label '${k}' already exists for console.time()`);
      return;
    }
    const now = globalThis.performance ? globalThis.performance.now() : Date.now();
    this._times.set(k, now);
  }

  timeLog(label = 'default', ...args) {
    const k = String(label);
    if (!this._times.has(k)) {
      this._write(this._stderr, `Warning: No such label '${k}' for console.timeLog()`);
      return;
    }
    const start = this._times.get(k);
    const now = globalThis.performance ? globalThis.performance.now() : Date.now();
    const dur = (now - start).toFixed(3);
    const extra = args.length > 0 ? ' ' + this._format(args) : '';
    this._write(this._stdout, `${k}: ${dur}ms${extra}`);
  }

  timeEnd(label = 'default') {
    const k = String(label);
    if (!this._times.has(k)) {
      this._write(this._stderr, `Warning: No such label '${k}' for console.timeEnd()`);
      return;
    }
    const start = this._times.get(k);
    this._times.delete(k);
    const now = globalThis.performance ? globalThis.performance.now() : Date.now();
    const dur = (now - start).toFixed(3);
    this._write(this._stdout, `${k}: ${dur}ms`);
  }

  table(tabularData, _properties) {
    this._write(this._stdout, inspect(tabularData, this._inspectOptions));
  }
}

const g = globalThis.console || new Console(core.process.stdout, core.process.stderr);
const bind = (name) => (typeof g[name] === 'function' ? g[name].bind(g) : (...args) => Console.prototype[name].apply(g, args));

export const log = bind('log');
export const info = bind('info');
export const warn = bind('warn');
export const error = bind('error');
export const debug = bind('debug');
export const dir = bind('dir');
export const dirxml = bind('dirxml');
export const trace = bind('trace');
export const assert = bind('assert');
export const clear = bind('clear');
export const count = bind('count');
export const countReset = bind('countReset');
export const group = bind('group');
export const groupCollapsed = bind('groupCollapsed');
export const groupEnd = bind('groupEnd');
export const time = bind('time');
export const timeLog = bind('timeLog');
export const timeEnd = bind('timeEnd');
export const table = bind('table');

const consoleModule = Object.assign(Object.create(null), {
  Console,
  log,
  info,
  warn,
  error,
  debug,
  dir,
  dirxml,
  trace,
  assert,
  clear,
  count,
  countReset,
  group,
  groupCollapsed,
  groupEnd,
  time,
  timeLog,
  timeEnd,
  table,
});

export default consoleModule;
