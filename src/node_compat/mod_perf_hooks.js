// node:perf_hooks — Web/Node Performance API & PerformanceObserver.
// Zero RegExp literals (runtime source rule).

const MAX_PERF_ENTRIES = 10000;
const _entries = [];
const _observers = new Set();

function _now() {
  if (globalThis.performance && typeof globalThis.performance.now === 'function') {
    return globalThis.performance.now();
  }
  return Date.now();
}

const _timeOrigin =
  globalThis.performance && typeof globalThis.performance.timeOrigin === 'number'
    ? globalThis.performance.timeOrigin
    : Date.now();

export class PerformanceEntry {
  constructor(name = '', entryType = '', startTime = 0, duration = 0) {
    this.name = String(name);
    this.entryType = String(entryType);
    this.startTime = Number(startTime);
    this.duration = Number(duration);
  }
  toJSON() {
    return {
      name: this.name,
      entryType: this.entryType,
      startTime: this.startTime,
      duration: this.duration,
    };
  }
}

export class PerformanceMark extends PerformanceEntry {
  constructor(name, options) {
    const opts = options && typeof options === 'object' ? options : {};
    const startTime = opts.startTime !== undefined ? Number(opts.startTime) : _now();
    super(name, 'mark', startTime, 0);
    this.detail = opts.detail !== undefined ? opts.detail : null;
  }
  toJSON() {
    return {
      name: this.name,
      entryType: this.entryType,
      startTime: this.startTime,
      duration: this.duration,
      detail: this.detail,
    };
  }
}

export class PerformanceMeasure extends PerformanceEntry {
  constructor(name, startTime = 0, duration = 0, detail = null) {
    super(name, 'measure', startTime, duration);
    this.detail = detail;
  }
  toJSON() {
    return {
      name: this.name,
      entryType: this.entryType,
      startTime: this.startTime,
      duration: this.duration,
      detail: this.detail,
    };
  }
}

export class PerformanceObserverEntryList {
  constructor(entries = []) {
    this._entries = entries;
  }
  getEntries() {
    return this._entries.slice();
  }
  getEntriesByName(name, type) {
    const n = String(name);
    return this._entries.filter(
      (e) => e.name === n && (type === undefined || e.entryType === type),
    );
  }
  getEntriesByType(type) {
    const t = String(type);
    return this._entries.filter((e) => e.entryType === t);
  }
}

function _recordEntry(entry) {
  _entries.push(entry);
  if (_entries.length >= MAX_PERF_ENTRIES + 1024) {
    _entries.splice(0, _entries.length - MAX_PERF_ENTRIES);
  }
  for (const obs of _observers) {
    if (obs._types.has(entry.entryType)) {
      if (obs._queue.length < MAX_PERF_ENTRIES) {
        obs._queue.push(entry);
      }
      obs._schedule();
    }
  }
}

function _findLastMark(name) {
  const n = String(name);
  for (let i = _entries.length - 1; i >= 0; i--) {
    if (_entries[i].entryType === 'mark' && _entries[i].name === n) {
      return _entries[i].startTime;
    }
  }
  const err = new Error(`The "${n}" performance mark has not been set`);
  err.code = 'ERR_INVALID_PERFORMANCE_MARK';
  throw err;
}

function _resolveMarkOrTimestamp(val) {
  if (typeof val === 'number') return val;
  if (typeof val === 'string') return _findLastMark(val);
  return 0;
}

export class PerformanceObserver {
  constructor(callback) {
    if (typeof callback !== 'function') {
      const err = new TypeError('The "callback" argument must be of type function.');
      err.code = 'ERR_INVALID_ARG_TYPE';
      throw err;
    }
    this._callback = callback;
    this._types = new Set();
    this._queue = [];
    this._scheduled = false;
  }

  observe(options) {
    if (!options || typeof options !== 'object') {
      const err = new TypeError('The "options" argument must be an object.');
      err.code = 'ERR_INVALID_ARG_TYPE';
      throw err;
    }
    const types = Array.isArray(options.entryTypes)
      ? options.entryTypes
      : typeof options.type === 'string'
        ? [options.type]
        : null;
    if (!types || types.length === 0) {
      const err = new TypeError('An observe() call must specify entryTypes or type.');
      err.code = 'ERR_INVALID_ARG_VALUE';
      throw err;
    }
    if (Array.isArray(options.entryTypes)) {
      this._types.clear();
    }
    for (const t of types) {
      this._types.add(String(t));
    }
    _observers.add(this);
    if (options.buffered) {
      for (const e of _entries) {
        if (this._types.has(e.entryType)) this._queue.push(e);
      }
      if (this._queue.length > 0) this._schedule();
    }
  }

  disconnect() {
    _observers.delete(this);
    this._types.clear();
    this._queue.length = 0;
  }

  takeRecords() {
    return this._queue.splice(0, this._queue.length);
  }

  _schedule() {
    if (this._scheduled) return;
    this._scheduled = true;
    queueMicrotask(() => {
      this._scheduled = false;
      if (this._queue.length === 0) return;
      const batch = this._queue.splice(0, this._queue.length);
      this._callback(new PerformanceObserverEntryList(batch), this);
    });
  }

  static get supportedEntryTypes() {
    return ['mark', 'measure', 'function'];
  }
}

export class Performance {
  get timeOrigin() {
    return _timeOrigin;
  }

  now() {
    return _now();
  }

  mark(name, options) {
    const entry = new PerformanceMark(name, options);
    _recordEntry(entry);
    return entry;
  }

  measure(name, startOrMeasureOptions, endMark) {
    let startTime = 0;
    let endTime = _now();
    let detail = null;
    if (startOrMeasureOptions && typeof startOrMeasureOptions === 'object') {
      detail = startOrMeasureOptions.detail !== undefined ? startOrMeasureOptions.detail : null;
      const hasStart = startOrMeasureOptions.start !== undefined;
      const hasEnd = startOrMeasureOptions.end !== undefined;
      const hasDuration = startOrMeasureOptions.duration !== undefined;
      if (hasStart) startTime = _resolveMarkOrTimestamp(startOrMeasureOptions.start);
      if (hasEnd) endTime = _resolveMarkOrTimestamp(startOrMeasureOptions.end);
      else if (hasStart && hasDuration) endTime = startTime + Number(startOrMeasureOptions.duration);
      else if (!hasStart && hasEnd && hasDuration) startTime = endTime - Number(startOrMeasureOptions.duration);
    } else {
      if (startOrMeasureOptions !== undefined) {
        startTime = _resolveMarkOrTimestamp(startOrMeasureOptions);
      }
      if (endMark !== undefined) {
        endTime = _resolveMarkOrTimestamp(endMark);
      }
    }
    const entry = new PerformanceMeasure(name, startTime, endTime - startTime, detail);
    _recordEntry(entry);
    return entry;
  }

  clearMarks(name) {
    for (let i = _entries.length - 1; i >= 0; i--) {
      if (_entries[i].entryType === 'mark' && (name === undefined || _entries[i].name === String(name))) {
        _entries.splice(i, 1);
      }
    }
  }

  clearMeasures(name) {
    for (let i = _entries.length - 1; i >= 0; i--) {
      if (_entries[i].entryType === 'measure' && (name === undefined || _entries[i].name === String(name))) {
        _entries.splice(i, 1);
      }
    }
  }

  clearResourceTimings() {}
  setResourceTimingBufferSize() {}

  getEntries() {
    return _entries.slice();
  }

  getEntriesByName(name, type) {
    const n = String(name);
    return _entries.filter((e) => e.name === n && (type === undefined || e.entryType === type));
  }

  getEntriesByType(type) {
    const t = String(type);
    return _entries.filter((e) => e.entryType === t);
  }

  timerify(fn) {
    if (typeof fn !== 'function') {
      const err = new TypeError('The "fn" argument must be of type function.');
      err.code = 'ERR_INVALID_ARG_TYPE';
      throw err;
    }
    const name = fn.name || 'anonymous';
    return function timerified(...args) {
      const start = _now();
      try {
        return fn.apply(this, args);
      } finally {
        _recordEntry(new PerformanceEntry(name, 'function', start, _now() - start));
      }
    };
  }

  eventLoopUtilization(u1, u2) {
    if (u1 && u2) return { idle: 0, active: 0, utilization: 0 };
    return { idle: 0, active: _now(), utilization: 1 };
  }

  toJSON() {
    return {
      timeOrigin: this.timeOrigin,
    };
  }
}

export const performance = new Performance();
export const timerify = performance.timerify;
export const eventLoopUtilization = performance.eventLoopUtilization;

export const constants = Object.freeze({
  NODE_PERFORMANCE_GC_MAJOR: 4,
  NODE_PERFORMANCE_GC_MINOR: 1,
  NODE_PERFORMANCE_GC_MINOR_MARK_SWEEP: 2,
  NODE_PERFORMANCE_GC_INCREMENTAL: 8,
  NODE_PERFORMANCE_GC_WEAKCB: 16,
  NODE_PERFORMANCE_GC_FLAGS_NO: 0,
  NODE_PERFORMANCE_GC_FLAGS_CONSTRUCT_RETAINED: 2,
  NODE_PERFORMANCE_GC_FLAGS_FORCED: 4,
  NODE_PERFORMANCE_GC_FLAGS_SYNCHRONOUS_PHANTOM_PROCESSING: 8,
  NODE_PERFORMANCE_GC_FLAGS_ALL_AVAILABLE_GARBAGE: 16,
  NODE_PERFORMANCE_GC_FLAGS_ALL_EXTERNAL_MEMORY: 32,
  NODE_PERFORMANCE_GC_FLAGS_SCHEDULE_IDLE: 64,
});

export function monitorEventLoopDelay() {
  return {
    enable() { return true; },
    disable() { return true; },
    reset() {},
    min: 0, max: 0, mean: 0, stddev: 0, exceeds: 0,
    percentile() { return 0; },
    percentiles: new Map(),
  };
}

const perfExports = {
  performance,
  Performance,
  PerformanceEntry,
  PerformanceMark,
  PerformanceMeasure,
  PerformanceObserver,
  PerformanceObserverEntryList,
  constants,
  monitorEventLoopDelay,
  timerify,
  eventLoopUtilization,
};

export default perfExports;
