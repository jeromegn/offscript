// One worker per run. Compile a classic script in Wasm, then let the browser
// instantiate the generated Wasm GC module. Neither stage evaluates host JS.
'use strict';

const message = (type, text) => postMessage({ type, text });
const decode = bytes => new TextDecoder().decode(bytes);
const badFd = () => 8; // WASI preview 1 EBADF
const noFiles = () => 44; // ENOENT

async function compilerModule() {
  const response = await fetch('offscript-compiler.wasm.gz');
  if (!response.ok) throw new Error('Could not download the Offscript compiler (HTTP ' + response.status + ').');
  // A static host can serve .gz as a file or use Content-Encoding: gzip.
  const body = response.headers.get('Content-Encoding') === 'gzip'
    ? response.body : response.body.pipeThrough(new DecompressionStream('gzip'));
  return WebAssembly.compileStreaming(new Response(body, {
    headers: { 'Content-Type': 'application/wasm' }
  }));
}

// The compiler reads UTF-8 on stdin and returns binary Wasm on stdout.
// Limit the size of both outputs before retaining data from guest memory.
function runModule(module, input) {
  const compiling = input !== null;
  const limit = compiling ? 16 << 20 : 64 << 10;
  let memory, dataView, cursor = 0;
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
        throw new RangeError(compiling ? 'Compiled module is too large.' : 'Console output exceeded 64 KiB.');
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
        const start = cursor;
        for (let i = 0; i < count && cursor < input.length; i++, iovs += 8) {
          const at = data.getUint32(iovs, true);
          const len = Math.min(input.length - cursor, data.getUint32(iovs + 4, true));
          new Uint8Array(data.buffer, at, len).set(input.subarray(cursor, cursor + len));
          cursor += len;
        }
        write32(read, cursor - start);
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
      path_filestat_get: noFiles, path_open: noFiles
    });
  }
  const imports = { wasi_snapshot_preview1: wasi };
  if (!compiling) {
    Object.assign(imports, scriptImports());
    for (const { module: host, name } of WebAssembly.Module.imports(module)) {
      if (!Object.hasOwn(imports[host] || {}, name)) {
        const feature = host.startsWith('offscript:') ? host.slice(10) : host;
        throw new Error('This script needs the ' + feature + ' API. Run it with the Offscript CLI.');
      }
    }
  }
  const { exports } = new WebAssembly.Instance(module, imports);
  memory = exports.memory;
  try {
    if (compiling) exports._start();
    else if (exports['wasi:cli/run@0.2.1#run']() !== 0) throw new Exit('Script failed.');
  } catch (error) {
    if (error instanceof RangeError || (compiling && !(error instanceof Exit))) throw error;
    const log = decode(output.subarray(0, size)).trim();
    if (!log) throw error;
    throw new Error(error instanceof Exit || !error.message ? log : log + '\n' + error.message);
  }
  return output.subarray(0, size);
}

function scriptImports() {
  const unsupported = () => { throw new Error('This feature needs the Offscript CLI.'); };
  return {
    'wasi:io/poll@0.2.1': { poll(ptr, count) { if (count !== 0) unsupported(); } },
    'wasi:clocks/monotonic-clock@0.2.1': { 'subscribe-duration': unsupported },
    'offscript:js': {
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

self.onmessage = async ({ data: { source, compiler } }) => {
  try {
    if (typeof source !== 'string' || source.length > 16384) {
      throw new Error('Use at most 16,384 characters.');
    }
    if (!compiler) {
      message('status', 'Loading Offscript…');
      compiler = await compilerModule();
      // Share code with later workers, never the instance or its memory.
      postMessage({ type: 'compiler', module: compiler });
    }
    message('status', 'Compiling JavaScript…');
    const bytes = runModule(compiler, new TextEncoder().encode(source));
    message('status', 'Running Wasm…');
    const module = await WebAssembly.compile(bytes);
    message('result', decode(runModule(module, null)));
  } catch (error) {
    message('error', error.message || String(error));
  }
};
