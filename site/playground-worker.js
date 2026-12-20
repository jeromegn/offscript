// Run one checked TypeScript script in an isolated Tier 0 instance.
// Both Wasm modules are static. Editor text becomes bytecode, never host JS.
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

// WASI stdin carries the runtime name table and UTF-8 input in separate
// chunks. The checker writes the script record to stdout.
// Limit the size of both outputs before retaining data from guest memory.
function runModule(module, input, record) {
  const compiling = !!input;
  const limit = compiling ? 16 << 20 : 64 << 10;
  let memory, dataView, chunk = 0, cursor = 0;
  let output = new Uint8Array(4096), size = 0;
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
  if (!compiling) Object.assign(imports, scriptImports(view, record));
  const { exports } = new WebAssembly.Instance(module, imports);
  memory = exports.memory;
  try {
    if (compiling) exports._start();
    else interpret(exports, record);
  } catch (error) {
    if (error instanceof RangeError || (compiling && !(error instanceof Exit))) throw error;
    const log = decode(output.subarray(0, size)).trim();
    if (!log) throw error;
    throw new Error(error instanceof Exit || !error.message ? log : log + '\n' + error.message);
  }
  return output.subarray(0, size);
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

function interpret(exports, record) {
  const { memory } = exports;
  const scratch = record.start + record.code.length;
  const end = scratch + record.scratch;
  if (end > memory.buffer.byteLength) memory.grow(Math.ceil((end - memory.buffer.byteLength) / 65536));
  new Uint8Array(memory.buffer, record.start, record.code.length).set(record.code);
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
    exports['func/fs_tier0_script_record'](record.root);
    exports['func/fs_promise_drain']();
    record.entries = exports['global/fs_tier0_entries'].value;
  } catch (error) {
    if (error instanceof WebAssembly.Exception && error.is(exports['tag/JSException'])) {
      exports['func/fs_script_report_failure'](error.getArg(exports['tag/JSException'], 0));
    }
    throw error;
  }
}

function scriptImports(view, record) {
  let source; // Decode on the first Function.prototype.toString request only.
  const unsupported = () => { throw new Error('This feature needs the Offscript CLI.'); };
  return {
    'wasi:io/poll@0.2.1': { poll(ptr, count) { if (count !== 0) unsupported(); } },
    'wasi:clocks/monotonic-clock@0.2.1': { 'subscribe-duration': unsupported },
    'offscript:engines': { load: unsupported },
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
      now: Date.now, stack_capture: () => -1, stack_format: () => 0,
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
      // survive until the worker ends, even if their collection is dropped.
      publish() {}
    }
  };
}

self.onmessage = async ({ data: { source, modules } }) => {
  try {
    if (typeof source !== 'string' || source.length > 16384) {
      throw new Error('Use at most 16,384 characters.');
    }
    if (!modules) {
      message('status', 'Loading Offscript…');
      const [compiler, runtime] = await Promise.all([loadModule('offscript-compiler'), loadModule('offscript-runtime')]);
      modules = { compiler, runtime };
      postMessage({ type: 'modules', compiler, runtime });
    }
    const { compiler, runtime } = modules;
    message('status', 'Checking TypeScript…');
    const [names] = WebAssembly.Module.customSections(runtime, 'offscript.tier0.names');
    if (!names) throw new Error('Missing Offscript runtime metadata.');
    const bytes = runModule(compiler, [new Uint8Array(names), new TextEncoder().encode(source)]);
    const record = readRecord(bytes);
    message('status', 'Running Tier 0…');
    const text = decode(runModule(runtime, null, record));
    postMessage({ type: 'result', text, entries: record.entries });
  } catch (error) {
    message('error', error.message || String(error));
  }
};
