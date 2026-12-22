// Run a checked TypeScript script or project in an isolated Tier 0 instance.
// The Wasm modules are static. Editor text becomes bytecode, never host JS.
'use strict';

const message = (type, text) => postMessage({ type, text });
const decode = bytes => new TextDecoder().decode(bytes);
const badFd = () => 8; // WASI preview 1 EBADF
const noFiles = () => 44; // ENOENT

async function loadModule(name) {
  const response = await fetch(name + '.wasm.gz');
  if (!response.ok) throw new Error('Could not download Offscript (HTTP ' + response.status + ').');
  // A static host can serve .gz as a file or use Content-Encoding: gzip.
  const body = response.headers.get('Content-Encoding') === 'gzip'
    ? response.body : response.body.pipeThrough(new DecompressionStream('gzip'));
  return WebAssembly.compileStreaming(new Response(body, {
    headers: { 'Content-Type': 'application/wasm' }
  }));
}

// A worker keeps one checker for repeated edits. The interpreter always
// gets its own instance, including on bytecode cache hits.
let warmCompiler;
function runModule(module, input, record) {
  if (!input) return instantiate(module, false, record)(null);
  const run = warmCompiler?.module === module ? warmCompiler.run : instantiate(module, true);
  warmCompiler = null; // A trap or interrupted host call invalidates the instance.
  return run(input);
}

// WASI stdin carries the runtime name table and UTF-8 input in separate
// chunks. The checker writes the script record to stdout.
// Limit the size of both outputs before retaining data from guest memory.
function instantiate(module, compiling, record) {
  const limit = compiling ? 16 << 20 : 64 << 10;
  let memory, dataView, input, chunk, cursor, output, size;
  function view() {
    // Memory growth can replace the ArrayBuffer between imports.
    if (dataView?.buffer !== memory.buffer) dataView = new DataView(memory.buffer);
    return dataView;
  }
  const write32 = (at, n) => view().setUint32(at, n, true);
  class Exit extends Error {}
  const exit = code => { throw new Exit('Exited with status ' + code); };
  function write(fd, iovs, count, written) {
    if (fd !== 1 && fd !== 2) return badFd();
    const data = view();
    const start = size;
    for (let i = 0; i < count; i++, iovs += 8) {
      const from = data.getUint32(iovs, true);
      const len = data.getUint32(iovs + 4, true);
      if (size + len > limit) {
        throw new RangeError(compiling ? 'Tier 0 data is too large.' : 'Console output exceeded 64 KiB.');
      }
      if (size + len > output.length) {
        const next = new Uint8Array(Math.min(limit, Math.max(output.length * 2, size + len)));
        next.set(output.subarray(0, size));
        output = next;
      }
      output.set(new Uint8Array(data.buffer, from, len), size);
      size += len;
    }
    write32(written, size - start);
    return 0;
  }
  const wasi = { fd_write: write, proc_exit: exit };
  if (compiling) {
    Object.assign(wasi, {
      fd_read(fd, iovs, count, read) {
        if (fd !== 0) return badFd();
        const data = view();
        let total = 0;
        for (let i = 0; i < count && chunk < input.length; i++, iovs += 8) {
          const at = data.getUint32(iovs, true);
          const buf = input[chunk];
          const len = Math.min(buf.length - cursor, data.getUint32(iovs + 4, true));
          new Uint8Array(data.buffer, at, len).set(buf.subarray(cursor, cursor + len));
          total += len;
          cursor += len;
          if (cursor === buf.length) { chunk++; cursor = 0; }
        }
        write32(read, total);
        return 0;
      },
      environ_sizes_get(count, bytes) { write32(count, 0); write32(bytes, 0); return 0; },
      environ_get() { return 0; },
      clock_time_get(id, precision, at) {
        view().setBigUint64(at, BigInt(Math.floor((id ? performance.now() : Date.now()) * 1e6)), true);
        return 0;
      },
      random_get(at, len) {
        crypto.getRandomValues(new Uint8Array(memory.buffer, at, len));
        return 0;
      },
      fd_close: badFd, fd_fdstat_get: badFd, fd_filestat_get: badFd, fd_readdir: badFd,
      fd_prestat_get: badFd, fd_prestat_dir_name: badFd, fd_seek: badFd,
      path_filestat_get: noFiles, path_open: noFiles, path_rename: noFiles,
      path_unlink_file: noFiles, sched_yield: () => 0
    });
  }
  const imports = { wasi_snapshot_preview1: wasi };
  if (!compiling) Object.assign(imports, scriptImports(view, record, () => exports));
  const { exports } = new WebAssembly.Instance(module, imports);
  memory = exports.memory;
  return function run(chunks) {
    input = chunks;
    chunk = cursor = size = 0;
    output = new Uint8Array(4096);
    try {
      if (!compiling) interpret(exports, record);
      else if (!exports.offscript_check) exports._start(); // Previous static asset.
      else {
        const status = exports.offscript_check();
        // Wasm memory cannot shrink. Discard a checker enlarged by a big project.
        if (memory.buffer.byteLength <= (64 << 20)) warmCompiler = { module, run };
        if (status) exit(status);
      }
      return output.subarray(0, size);
    } catch (error) {
      if (error instanceof RangeError || (compiling && !(error instanceof Exit))) throw error;
      const log = decode(output.subarray(0, size)).trim();
      if (!log) throw error;
      throw new Error(error instanceof Exit || !error.message ? log : log + '\n' + error.message);
    } finally {
      input = output = dataView = null;
    }
  }
}

// Match the direct script linker's layout in src/units/standalone.rs.
function readRecord(bytes) {
  const data = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const word = n => data.getUint32(n * 4, true);
  const length = word(4);
  const header = 12 * 4;
  return {
    start: word(0), root: word(1), directory: word(2), count: word(3), scratch: word(5),
    names: word(6), index: word(7), slots: word(8), nameCount: word(9),
    low: word(10), high: word(11),
    code: bytes.subarray(header, header + length), source: bytes.subarray(header + length)
  };
}

function writeString(memory, offset, text) {
  const end = offset + text.length * 2;
  if (end > memory.buffer.byteLength) memory.grow(Math.ceil((end - memory.buffer.byteLength) / 65536));
  const data = new DataView(memory.buffer, offset, text.length * 2);
  for (let i = 0; i < text.length; i++) data.setUint16(i * 2, text.charCodeAt(i), true);
}

function interpret(exports, record) {
  const { memory } = exports;
  const config = record.config;
  const offset = record.start + record.code.length;
  const scratch = config ? (offset + config.length * 2 + 3) & ~3 : offset;
  const end = scratch + record.scratch;
  if (end > memory.buffer.byteLength) memory.grow(Math.ceil((end - memory.buffer.byteLength) / 65536));
  new Uint8Array(memory.buffer, record.start, record.code.length).set(record.code);
  if (config) writeString(memory, offset, config);
  exports['global/free_memory_offset'].value = scratch;
  exports['global/fs_scratch_end'].value = end;
  exports['global/fs_unit_data_start'].value = record.start;
  exports['global/fs_unit_names'].value = record.names;
  exports['global/fs_unit_index_offset'].value = record.index;
  exports['global/fs_unit_index_size'].value = record.slots;
  exports['global/fs_unit_index_count'].value = record.nameCount;
  exports['global/fs_tier0_policy_threshold'].value = -1;
  exports['global/fs_tier0_directory'].value = record.directory;
  exports['global/fs_tier0_count'].value = record.count;
  try {
    exports['func/fs_runtime_start']();
    if (config) exports['func/fs_project_input'](offset, config.length);
    record.ready = performance.now();
    exports['func/fs_tier0_script_record'](record.root);
    exports['func/fs_promise_drain']();
    if (record.clock) {
      // Start with no ready IDs. main_loop asks poll() for the next live
      // timer after draining each callback's promise jobs. An HTTP response
      // ends the turn even if its upstream still has a timeout pending.
      const scratch = exports['global/free_memory_offset'].value;
      new DataView(memory.buffer).setUint32(scratch, 0, true);
      do {
        if (record.http && record.result != null) break;
        exports['func/main_loop']();
      } while (record.clock.ready);
    }
    record.done = performance.now();
    record.entries = exports['global/fs_tier0_entries'].value;
  } catch (error) {
    if (error instanceof WebAssembly.Exception && error.is(exports['tag/JSException'])) {
      exports['func/fs_script_report_failure'](error.getArg(exports['tag/JSException'], 0));
    }
    throw error;
  }
}

// The native crypto callback is synchronous. Reuse the bundled SHA-256
// implementation and read the runtime's snapshot directly from Wasm memory.
// Return null on success or the same error index as crates/crypto-host.
let sha256;
function projectCrypto(memory, op, input, output, algorithm) {
  if (op === 1) {
    crypto.getRandomValues(new Uint8Array(memory.buffer, Number(input), Number(output)));
    return null;
  }
  if (op === 2 && algorithm === 2) {
    const bytes = new Uint8Array(memory.buffer, Number(input & 0xffffffffn), Number(input >> 32n));
    const hash = sha256.create();
    hash.update(bytes);
    hash.digestInto(new Uint8Array(memory.buffer, Number(output), 32));
    hash.destroy();
    return null;
  }
  return 28; // NotSupportedError
}

// The playground advances a private clock to each deadline. Keep only
// numeric deadlines here. Cancellation and callbacks belong to Offscript.
function pollTimer(data, clock, ptr, count, out) {
  clock.ready = count !== 0;
  if (!count) return;
  // The guest lists live handles in slot order. Break ties by creation
  // order, even when clearTimeout has freed an earlier slot.
  let first = data.getUint32(ptr, true);
  const due = clock.due;
  for (let i = 1; i < count; i++) {
    const id = data.getUint32(ptr + i * 4, true);
    if (due[id] < due[first] || (due[id] === due[first] && id < first)) first = id;
  }
  clock.now = due[first];
  data.setUint32(out, 1, true);
  data.setUint32(out + 4, first, true);
}

// The Rust codec works on 64 KiB chunks. Its guest GC arrays are opaque
// in JS, so transfer them through the interpreter's 32 KiB scratch area.
// Linear input can go directly into the codec's shared input buffer.
function compressionHost(getGuest) {
  let codec, address, total = 0;
  const chunk = 65536;
  return {
    create(format, mode) {
      if (format === -1) return 1; // Capability check during runtime startup.
      if (format === 3) throw new Error('Brotli requires the Offscript CLI.');
      if (!codec) {
        codec = new WebAssembly.Instance(saved.codec, {wasi_snapshot_preview1: {
          environ_get: badFd, environ_sizes_get: badFd, fd_write: badFd,
          proc_exit() { throw new Error('Compression failed.'); }
        }}).exports;
        address = codec.buffers();
      }
      const index = codec.create(format, mode);
      if (index < 0) throw new RangeError('Use at most four concurrent compression streams.');
      return {index};
    },
    process(op, handle, bytes, offset, length, result) {
      if (op === 2) {
        codec.release_codec(handle.index);
        return null;
      }
      const guest = getGuest();
      const memory = guest.memory.buffer;
      const scratch = guest['global/free_memory_offset'].value;
      const linear = length < 0;
      const size = linear ? -1 - length : length;
      const input = address + 8;
      if (size) {
        const dest = new Uint8Array(codec.memory.buffer, input, size);
        if (linear) dest.set(new Uint8Array(memory, offset, size));
        else for (let at = 0; at < size; at += 32768) {
          const n = Math.min(size - at, 32768);
          guest['func/fs_codec_copy_to_memory'](bytes, offset + at, scratch, n);
          dest.set(new Uint8Array(memory, scratch, n), at);
        }
      }
      const status = codec.step(handle.index, size, op === 1);
      // Step can grow codec memory, invalidating the previous buffer.
      const counts = new DataView(codec.memory.buffer, address, 8);
      const written = counts.getUint32(4, true);
      const reply = new DataView(memory, result, 8);
      reply.setUint32(0, counts.getUint32(0, true), true);
      reply.setInt32(4, status, true);
      if (!written) return 0;
      if ((total += written) > (4 << 20)) throw new RangeError('Compression stream output exceeded 4 MiB.');
      const output = guest['func/fs_project_bytes'](written);
      for (let at = 0; at < written; at += 32768) {
        const n = Math.min(written - at, 32768);
        new Uint8Array(memory, scratch, n).set(new Uint8Array(codec.memory.buffer, input + chunk + at, n));
        guest['func/fs_codec_copy_from_memory'](output, at, scratch, n);
      }
      return output;
    }
  };
}

function scriptImports(view, record, getGuest) {
  let source; // Decode on the first Function.prototype.toString request only.
  const unsupported = () => { throw new Error('This feature needs the Offscript CLI.'); };
  return {
    'wasi:io/poll@0.2.1': {
      poll(ptr, count, out) {
        if (record.clock) pollTimer(view(), record.clock, ptr, count, out);
        else if (count) unsupported();
      }
    },
    'wasi:clocks/monotonic-clock@0.2.1': {
      'subscribe-duration'(ns) {
        if (!record.config) unsupported();
        const clock = record.clock ??= {now: Date.now(), due: []};
        // Bound both WASI's list in guest scratch and recurring intervals.
        if (clock.due.length >= 1024) throw new RangeError('A project can schedule up to 1,024 timers per run.');
        return clock.due.push(clock.now + Number(ns) / 1e6) - 1;
      }
    },
    'offscript:engines': { load: unsupported },
    'offscript:fetch': { integrity: unsupported },
    'offscript:compression': record.config ? compressionHost(getGuest) : {create: () => null, process: unsupported},
    'offscript:project': {
      crypto(op, _handle, a, b, c) { return projectCrypto(getGuest().memory, op, a, b, c); },
      exchange(op, offset, length) {
        const input = new TextDecoder('utf-16le').decode(new Uint8Array(view().buffer, offset, length * 2));
        if (op === 0 && record.result == null) {
          record.result = input;
          return 0;
        }
        if (op !== 1 || !record.sqlite || length > 65536) unsupported();
        const reply = offscriptSQLite.call(input);
        if (reply.length > 65536) throw new Error('SQLite reply exceeded 64 Ki characters.');
        writeString(getGuest().memory, offset, reply);
        return reply.length;
      }
    },
    'offscript:intl': { data_len: unsupported, data_read: unsupported, data_checksum: unsupported, locale_op: unsupported },
    'offscript:temporal': {
      tz_get: unsupported, tz_name: unsupported, tz_primary: unsupported,
      tz_offset: unsupported, tz_candidates: unsupported, tz_transition: unsupported,
      now_ns: unsupported, system_time_zone: unsupported
    },
    'offscript:js': {
      script_source(low, high, length, start, at, count) {
        if ((low >>> 0) !== record.low || (high >>> 0) !== record.high) return -1;
        source ??= decode(record.source);
        if (length !== source.length || start < 0 || count < 0 || start + count > length) return -1;
        const data = view();
        for (let i = 0; i < count; i++) data.setUint16(at + 2 * i, source.charCodeAt(start + i), true);
        return count;
      },
      ...Object.fromEntries(Object.getOwnPropertyNames(Math)
        .filter(key => typeof Math[key] === 'function').map(key => [key, Math[key]])),
      now: () => record.clock?.now ?? Date.now(), stack_capture: () => -1, stack_format: () => 0,
      // Local time for the playground is UTC.
      local_zone_push: unsupported, local_zone_select: unsupported, local_offset: () => 0,
      local_period_start: () => -Infinity, local_period_end: () => Infinity,
      local_abbreviation: () => 0x0300000000435455n
    },
    // One synchronous turn, with no finalizer delivery or manual GC.
    'offscript:weak': {
      ref(op, value) {
        if (op === 0 || op === 3) return new WeakRef(value);
        if (op === 1) return value.deref() ?? null;
        if (op === 2) return null;
        unsupported();
      },
      sentinel: () => ({}), pop_slot: () => -1, pop_cell: () => -1,
      collect: unsupported,
      // Wasm attaches the table to its key. The native host also registers it
      // for pruning when a collection dies. Here entries on live keys can
      // survive until the run ends, even if their collection is dropped.
      publish() {}
    }
  };
}

// Reuse compiled modules across worker restarts. The page holds no guest
// instances. A guide that runs only projects never loads the smaller runtime.
let saved, compiling, scripts, projects, previous;
async function load(project) {
  const kind = project ? 'project' : 'runtime';
  compiling ??= saved.compiler || loadModule('offscript-compiler');
  const runtimeTask = saved[kind] || loadModule('offscript-' + kind);
  if (project) importScripts('playground-project.js');
  const [compiler, runtime, bundler, hashes, codec] = await Promise.all([
    compiling, runtimeTask, project && offscriptProject.initialize(saved.bundler),
    project && import('./playground-node/vendor/sha256.js'),
    project && (saved.codec || loadModule('offscript-codec'))
  ]);
  if (project) {
    sha256 = hashes.sha256;
    saved.codec = codec;
  }
  const [table] = WebAssembly.Module.customSections(runtime, 'offscript.tier0.names');
  if (!table) throw new Error('Missing Offscript runtime metadata.');
  const names = new Uint8Array(table);
  if (!saved[kind]) {
    // Make first-use compilation a setup cost, independent of user input.
    const probe = runModule(compiler, [names, new TextEncoder().encode('void 0;')]);
    runModule(runtime, null, readRecord(probe));
    saved.compiler = compiler;
    saved[kind] = runtime;
    if (bundler) saved.bundler = bundler;
    postMessage({type: 'modules', modules: saved});
  }
  return {runtime, names, compiler};
}

// Capture the two guest hooks before evaluating the module graph. Return
// display data through a separate channel so stdout needs no special framing.
function wrap(js, sqlite) {
  return `((host, stringify) => {
    const __offscriptConfig = JSON.parse(globalThis.__offscriptInput);
    delete globalThis.__offscriptInput;
    delete globalThis.__offscriptHost;
    ${sqlite ? 'globalThis.__offscriptSQLite = input => host(1, input);' : ''}
    let value;
    function __offscriptReport(result) { value = result; }
    (async () => { "use strict";
      ${js}
    })().then(() => host(0, stringify(value)), error => host(0, stringify({failure:String(error)})));
  })(globalThis.__offscriptHost, JSON.stringify);`;
}

function unpack(record, text, lock) {
  if (!record.result) throw new Error('Project did not finish. Check for a pending promise or unsupported async operation.');
  const {response, changes, failure} = JSON.parse(record.result);
  if (typeof failure === 'string') throw new Error(text + failure);
  const map = (value, count, deleted) => value && typeof value === 'object' &&
    !Array.isArray(value) && Object.keys(value).length <= count &&
    Object.values(value).every(v => typeof v === 'string' || (deleted && v === null));
  if ((response && (!Number.isInteger(response.status) || typeof response.body !== 'string' ||
       !map(response.headers, 4096, false))) || (changes && !map(changes, 128, true))) {
    throw new Error('Invalid project output.');
  }
  return {text, result: {response, changes, lock}};
}

self.onmessage = async ({data: {source, modules, prepare}}) => {
  let loaded;
  try {
    saved ??= modules || {};
    if (prepare ? prepare === 'project' : typeof source !== 'string') {
      if (!prepare) message('status', 'Preparing project tools…');
      loaded = await (projects ??= load(true));
    } else {
      loaded = await (scripts ??= load(false));
    }
  } catch (error) {
    message('failed', error.message || String(error));
    return;
  }
  if (prepare) return;
  const timing = {};
  try {
    const project = typeof source !== 'string';
    if (project) {
      offscriptProject.validate(source);
    } else if (source.length > 16384 || source.startsWith('\0')) {
      throw new Error('Use at most 16,384 characters and no initial NUL.');
    }
    // Request edits, argv and the environment never change module code.
    const key = project ? JSON.stringify([source.mode, source.entry, source.upstream, source.files, source.dependencies]) : source;
    timing.cached = previous?.key === key && previous.project === project;
    let {bytes, lock, sqlite} = previous || {};
    if (!timing.cached) {
      let input = source;
      let linkMs = 0;
      lock = undefined;
      sqlite = false;
      if (project) {
        const bundle = await offscriptProject.bundle(source, text => message('status', text));
        lock = bundle.lock;
        sqlite = bundle.sqlite;
        linkMs = bundle.ms;
        const {entry, mode, files, upstream} = source;
        input = '\0' + JSON.stringify({entry, mode, files, upstream, javascript: wrap(bundle.js, sqlite)});
      }
      message('status', 'Checking TypeScript…');
      const start = performance.now();
      try {
        bytes = runModule(loaded.compiler, [loaded.names, new TextEncoder().encode(input)]);
      } finally {
        timing.checkMs = linkMs + performance.now() - start;
      }
      // Keep one small record, never an instance, a heap or console output.
      previous = bytes.buffer.byteLength <= 1024 * 1024 ? {key, project, bytes, lock, sqlite} : null;
    }
    if (sqlite) {
      message('status', 'Preparing SQLite…');
      if (!self.offscriptSQLite) importScripts('playground-sqlite.js');
      await offscriptSQLite.prepare();
    }
    message('status', 'Running Tier 0…');
    const start = performance.now();
    const record = readRecord(bytes);
    record.sqlite = sqlite;
    if (project) {
      const {mode, files, entry, argv, env, request} = source;
      record.http = mode === 'http';
      record.config = JSON.stringify(mode === 'node' ? {files, entry, argv, env} : request || {});
    }
    let output;
    try {
      output = runModule(loaded.runtime, null, record);
    } finally {
      const end = record.done ?? performance.now();
      if (sqlite) offscriptSQLite.reset();
      timing.initMs = (record.ready ?? end) - start;
      if (record.ready != null) timing.runMs = end - record.ready;
    }
    const text = decode(output);
    const result = project ? unpack(record, text, lock) : {text};
    postMessage({type: 'result', ...result, entries: record.entries, timing});
  } catch (error) {
    postMessage({type: 'error', text: error.message || String(error), timing});
  }
};
