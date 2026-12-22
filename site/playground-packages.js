// Classic worker. Packages are data for Offscript's virtual filesystem. Never
// import their code into the browser or run package manager lifecycle scripts.
'use strict';

self.offscriptPackages = (() => {
  const registry = 'https://registry.npmjs.org';
  const MiB = 1024 * 1024;
  const decoder = new TextDecoder('utf-8', { fatal: true });
  const exact = /^\d+\.\d+\.\d+(?:-[\w.-]+)?(?:\+[\w.-]+)?$/;
  const packageName = /^(?:@[a-z0-9~-][a-z0-9._~-]*\/)?[a-z0-9~-][a-z0-9._~-]*$/i;
  const limit = () => { throw new Error('This package or dependency tree exceeds the playground limits.'); };

  async function bytes(stream, max) {
    const reader = stream.getReader();
    let size = 0;
    const chunks = [];
    while (true) {
      const {done, value} = await reader.read();
      if (done) break;
      size += value.byteLength;
      if (size > max) {
        reader.cancel().catch(() => {});
        limit();
      }
      chunks.push(value);
    }
    if (chunks.length === 1) return chunks[0];
    const out = new Uint8Array(size);
    let offset = 0;
    for (const chunk of chunks) { out.set(chunk, offset); offset += chunk.byteLength; }
    return out;
  }

  async function download(url, archive = false) {
    let response;
    try {
      response = await fetch(url, {
        credentials: 'omit', redirect: 'error', referrerPolicy: 'no-referrer',
        headers: archive ? {} : {Accept: 'application/vnd.npm.install-v1+json'}
      });
    } catch {
      throw new Error('Could not download ' + url + '. Check your connection to npm.');
    }
    if (!response.ok) throw new Error('npm returned HTTP ' + response.status + ' for ' + url);
    return bytes(response.body, (archive ? 8 : 4) * MiB);
  }

  // Common npm stable ranges. Exact pins (including prereleases) and tags
  // use the registry's small per-version document instead of all versions.
  function compare(a, b) {
    return a[0] - b[0] || a[1] - b[1] || a[2] - b[2];
  }

  function comparator(term) {
    const m = /^(\^|~|<=?|>=?|=)?v?(\d+|[x*])(?:\.(\d+|[x*]))?(?:\.(\d+|[x*]))?$/i.exec(term);
    if (!m) return () => false;
    const base = m.slice(2).map(Number);
    const firstMissing = base.findIndex(Number.isNaN);
    const n = firstMissing === -1 ? 3 : firstMissing;
    base.fill(0, n);
    const prefix = (v, count) => {
      for (let i = 0; i < count; i++) if (base[i] !== v[i]) return false;
      return true;
    };
    switch (m[1]) {
      case '^': return v => compare(v, base) >= 0 && prefix(v, Math.min(n, base[0] ? 1 : base[1] ? 2 : 3));
      case '~': return v => compare(v, base) >= 0 && prefix(v, Math.min(n, 2));
      case '<': return v => compare(v, base) < 0;
      case '>': return v => compare(v, base) > 0 && !prefix(v, n);
      case '<=': return v => compare(v, base) <= 0 || prefix(v, n);
      case '>=': return v => compare(v, base) >= 0;
      default: return v => prefix(v, n);
    }
  }

  function selector(range) {
    const choices = range.split('||').map(part => part.trim()
      .replace(/^(\S+)\s+-\s+(\S+)$/, '>=$1 <=$2')
      .replace(/([<>=~^])\s+/g, '$1').split(/\s+/).map(comparator));
    return version => {
      if (version === range) return true;
      if (!/^\d+\.\d+\.\d+$/.test(version)) return false;
      const v = version.split('.').map(Number);
      return choices.some(terms => terms.every(test => test(v)));
    };
  }

  async function resolve(name, range) {
    const url = registry + '/' + name.replace('/', '%2F');
    if (range === '*') range = 'latest';
    const tag = /^[a-z][\w.-]*$/i.test(range) && !/^x$/i.test(range);
    const matches = selector(range);
    let manifest;
    if (exact.test(range) || tag) {
      manifest = JSON.parse(decoder.decode(await download(url + '/' + range)));
    } else {
      const {versions} = JSON.parse(decoder.decode(await download(url)));
      let best;
      for (const version of Object.keys(versions)) {
        if (!matches(version)) continue;
        const parts = version.split('.').map(Number);
        if (!best || compare(parts, best) > 0) {
          manifest = versions[version];
          best = parts;
        }
      }
    }
    if (!manifest || manifest.name !== name || !exact.test(manifest.version) ||
        (!tag && !matches(manifest.version))) {
      throw new Error('No supported npm version for ' + name + '@' + range + '. Try an exact version.');
    }
    const {version, dist} = manifest;
    if (!dist?.tarball?.startsWith(registry + '/') || !dist.integrity?.startsWith('sha512-')) {
      throw new Error(name + '@' + version + ' needs a public npm archive with SHA-512 integrity.');
    }
    return {version, url: dist.tarball, integrity: dist.integrity};
  }

  // Store only compressed archives. An index and its blobs change in one
  // read/write transaction, including concurrent tabs. Keep up to 8 selectors
  // per pin and evict the oldest archives after 64 packages or 32 MiB.
  function openCache() {
    return new Promise((resolve, reject) => {
      const request = indexedDB.open('offscript-npm', 1);
      request.onupgradeneeded = () => request.result.createObjectStore('packages');
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
  }

  function read(db, key) {
    return new Promise((resolve, reject) => {
      const request = db.transaction('packages').objectStore('packages').get(key);
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
  }

  function save(db, pin, archive) {
    return new Promise((resolve, reject) => {
      const tx = db.transaction('packages', 'readwrite');
      tx.oncomplete = () => resolve();
      tx.onabort = () => reject(tx.error);
      const store = tx.objectStore('packages');
      const request = store.get('index');
      request.onsuccess = () => {
        const index = request.result || [];
        const i = index.findIndex(old => old.key === pin.key);
        if (i >= 0) {
          const [old] = index.splice(i, 1);
          pin.ranges = [...new Set([...pin.ranges, ...old.ranges])].slice(0, 8);
        }
        index.unshift(pin);
        let size = 0;
        for (const [pos, item] of index.entries()) {
          size += item.size;
          if (size > 32 * MiB || pos >= 64) {
            for (const removed of index.splice(pos)) store.delete(removed.key);
            break;
          }
        }
        if (archive) store.put(archive, pin.key);
        store.put(index, 'index');
      };
    });
  }

  // Accept regular npm tar entries only. Ignore documentation, maps, binary
  // assets and declarations. Packages cannot mount links or other packages.
  function unpack(data, dir, files, budget) {
    function field(block) {
      const end = block.indexOf(0);
      return decoder.decode(end < 0 ? block : block.subarray(0, end));
    }
    let offset = 0;
    while (offset + 512 <= data.length && data[offset]) {
      if (++budget.entries > 12000) limit();
      const header = data.subarray(offset, offset + 512);
      const prefix = field(header.subarray(345, 500));
      const path = (prefix ? prefix + '/' : '') + field(header.subarray(0, 100));
      const octal = field(header.subarray(124, 136)).trim();
      const size = parseInt(octal, 8);
      offset += 512;
      if (!/^[0-7]+$/.test(octal) || offset + size > data.length) throw new Error('Invalid npm tar file.');
      const start = offset;
      offset += Math.ceil(size / 512) * 512;
      if (header[156] === 53) continue; // Directory
      if (header[156] !== 48 && header[156] !== 0) {
        throw new Error('Unsupported npm tar entry ' + path);
      }
      if (!path.startsWith('package/') || /[\\:\x00-\x1f]/.test(path) ||
          path.split('/').some(p => !p || p === '.' || p === '..' || p === 'node_modules')) {
        throw new Error('Invalid npm archive path ' + path);
      }
      if (!/\.(?:[cm]?[jt]sx?|json)$/i.test(path) || /\.d\.[cm]?ts$/i.test(path)) continue;
      const key = dir + '/' + path.slice(8);
      if (Object.hasOwn(files, key)) throw new Error('Duplicate npm archive path ' + path);
      budget.source += size;
      if (budget.source > 16 * MiB || (path === 'package/package.json' && size > 256 * 1024)) limit();
      files[key] = decoder.decode(data.subarray(start, start + size));
    }
    const manifest = files[dir + '/package.json'];
    if (!manifest) throw new Error('Missing package.json in ' + dir);
    return JSON.parse(manifest);
  }

  async function mount(db, name, range, dir, files, budget, status) {
    const index = db && await read(db, 'index').catch(() => null);
    const find = selector => index?.find(pin => pin.name === name &&
      (pin.version === selector || pin.ranges.includes(selector)));
    let pin = find(range);
    if (!pin) {
      status('Resolving ' + name + '@' + range + '…');
      const resolved = await resolve(name, range);
      pin = {name, ...resolved, key: name + '@' + resolved.version, ranges: [range]};
    }
    const stored = find(pin.version);
    const cached = stored && await read(db, pin.key).catch(() => null);
    if (!cached) status('Downloading ' + pin.key + '…');
    const archive = cached || await download(pin.url, true);
    const hash = await crypto.subtle.digest('SHA-512', archive);
    if ('sha512-' + btoa(String.fromCharCode(...new Uint8Array(hash))) !== pin.integrity) {
      throw new Error('Integrity check failed for ' + pin.key);
    }
    const compressed = new ReadableStream({start(stream) { stream.enqueue(archive); stream.close(); }});
    const tar = await bytes(compressed.pipeThrough(new DecompressionStream('gzip')),
      Math.min(16 * MiB, 32 * MiB - budget.tar));
    budget.tar += tar.length;
    const pkg = unpack(tar, dir, files, budget);
    if (pkg.name !== name || pkg.version !== pin.version) throw new Error('Unexpected package in ' + pin.key);
    if (db && (!cached || !stored.ranges.includes(range) && range !== pin.version)) {
      pin.size = archive.byteLength;
      // Private browsing and quota exhaustion must not break an installation.
      await save(db, pin, cached ? null : archive).catch(() => {});
    }
    return pkg;
  }

  // One immutable project per worker. The runner discards the worker on
  // Stop, on timeout, after inactivity and when navigating away.
  let hot;
  async function install(dependencies, status = () => {}) {
    const roots = Object.keys(dependencies).sort().map(name => [name, dependencies[name]]);
    if (roots.length > 24) limit();
    if (roots.length && !crypto.subtle) throw new Error('Use HTTPS or localhost to verify npm packages.');
    const key = JSON.stringify(roots);
    if (hot?.key === key) return hot.project;
    hot = null;
    const files = Object.create(null);
    const lock = Object.create(null);
    const budget = {entries: 0, source: 0, tar: 0};
    const queue = [];
    function enqueue(name, spec, parents, peer = false) {
      if (queue.length >= 256) limit();
      if (name.length > 214 || !packageName.test(name) || name === 'node_modules' ||
          typeof spec !== 'string' || spec.length > 160 || /[:/\\#]/.test(spec)) {
        throw new Error('Unsupported npm dependency ' + name + '. Use a public package and version.');
      }
      queue.push({name, range: spec.trim() || 'latest', parents, peer});
    }
    for (const [name, spec] of roots) enqueue(name, spec, ['']);
    const installed = new Map();
    const db = queue.length && await openCache().catch(() => null);
    try {
      // Resolve direct pins first so peers share a single instance. Hoist
      // transitives unless an incompatible version shadows the dependency.
      for (const {name, range, parents, peer} of queue) {
        const root = 'node_modules/' + name;
        const existing = parents.map(dir => installed.get(dir + root)).find(Boolean);
        if (existing && (existing.range === range || selector(range)(existing.version))) continue;
        if (peer && existing) throw new Error('Incompatible peer dependency ' + name + '@' + range);
        const dir = (existing ? parents[0] : '') + root;
        if (installed.size >= 24 || dir.length > 1024) limit();
        const pkg = await mount(db, name, range, dir, files, budget, status);
        installed.set(dir, {range, version: pkg.version});
        lock[existing ? dir : name] = pkg.version;
        const ancestors = existing ? [dir + '/', ...parents] : [dir + '/', ''];
        for (const [dep, spec] of Object.entries(pkg.dependencies || {})) {
          if (!Object.hasOwn(pkg.optionalDependencies || {}, dep)) enqueue(dep, spec, ancestors);
        }
        for (const [dep, spec] of Object.entries(pkg.peerDependencies || {})) {
          if (!pkg.peerDependenciesMeta?.[dep]?.optional && !Object.hasOwn(pkg.dependencies || {}, dep)) {
            enqueue(dep, spec, ancestors, true);
          }
        }
      }
    } finally {
      if (db) db.close();
    }
    const project = {files: Object.freeze(files), lock: Object.freeze(lock)};
    if (budget.source <= 6 * MiB) hot = {key, project};
    return project;
  }

  return {install};
})();
