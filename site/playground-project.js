// Classic worker only. The bundler sees an in-memory module graph. Package
// scripts and project code are data here, and execute only in Offscript.
'use strict';

self.offscriptProject = (() => {
  const assets = new Map();
  const builtins = new Set(['buffer', 'crypto', 'fs', 'fs/promises', 'path', 'process', 'url', 'util']);
  const reserved = new Set(('assert async_hooks child_process cluster console constants dgram ' +
    'diagnostics_channel dns domain events http http2 https inspector module net os ' +
    'perf_hooks punycode querystring readline repl sqlite stream string_decoder sys ' +
    'test timers tls trace_events tty v8 vm wasi worker_threads zlib').split(' '));
  const extensions = ['', '.ts', '.js', '.mjs', '.cjs', '.json', '.tsx', '.jsx', '.mts', '.cts'];
  const own = (obj, name) => Object.hasOwn(obj, name);

  function validate(project) {
    const {files, entry, mode, upstream} = project;
    if (!['script', 'node', 'http'].includes(mode) || !own(files, entry)) {
      throw new Error('Choose a valid entry file and runtime.');
    }
    if (upstream != null && (mode === 'script' || typeof upstream !== 'string' ||
        !own(files, upstream) || entry === upstream)) {
      throw new Error('Choose a separate upstream file in HTTP or Node.js mode.');
    }
    if (Object.keys(files).length > 32 || JSON.stringify(project).length > 256 * 1024) {
      throw new Error('Keep projects under 32 files and 256 KiB of serialized input.');
    }
    let size = 0;
    for (const [name, source] of Object.entries(files)) {
      if (name.length > 256 || /[\\:\x00-\x1f]/.test(name) ||
          name.split('/').some(p => !p || p === '.' || p === '..')) {
        throw new Error('Invalid relative file path ' + name);
      }
      if (typeof source !== 'string' || source.length > 16384 || (size += source.length) > 131072) {
        throw new Error('Use at most 16,384 characters per file and 131,072 per project.');
      }
    }
  }

  function join(dir, path) {
    const parts = dir ? dir.split('/') : [];
    for (const part of path.split('/')) {
      if (part === '..') {
        if (!parts.pop()) throw new Error('Import outside the project: ' + path);
      } else if (part && part !== '.') parts.push(part);
    }
    return parts.join('/');
  }

  const directory = path => path.slice(0, Math.max(0, path.lastIndexOf('/')));

  // Follow condition order in package.json. Only resolve files in the
  // current virtual tree, including nested node_modules for version conflicts.
  function exported(map, subpath, require) {
    if (map && typeof map === 'object' && Object.keys(map).some(key => key.startsWith('.'))) {
      if (own(map, subpath)) return exported(map[subpath], '.', require);
      for (const key of Object.keys(map).sort((a, b) => b.length - a.length)) {
        if (!key.includes('*')) continue;
        const [head, tail] = key.split('*');
        if (subpath.startsWith(head) && subpath.endsWith(tail)) {
          const target = exported(map[key], '.', require);
          return target?.replaceAll('*', () => subpath.slice(head.length, subpath.length - tail.length));
        }
      }
    } else if (subpath === '.') {
      if (typeof map === 'string') return map;
      for (const [condition, value] of Object.entries(map || {})) {
        if (Array.isArray(map) || condition === 'default' || condition === 'node' ||
            condition === (require ? 'require' : 'import') || (!require && condition === 'module')) {
          const target = exported(value, '.', require);
          if (target) return target;
        }
      }
    }
  }

  function resolver(read, project, missing) {
    const {mode, entry, upstream} = project;
    const manifests = new Map();
    function manifest(root) {
      const file = root + '/package.json';
      if (read(file) === undefined) return null;
      if (!manifests.has(file)) manifests.set(file, JSON.parse(read(file)));
      return manifests.get(file);
    }
    function find(path) {
      for (const ext of extensions) if (read(path + ext) !== undefined) return path + ext;
      if (/\.m?js$/.test(path)) {
        const ts = path.replace(/js$/, 'ts');
        if (read(ts) !== undefined) return ts;
      }
      for (const ext of extensions) if (read(path + '/index' + ext) !== undefined) return path + '/index' + ext;
    }
    return ({path, importer, kind, namespace}) => {
      if (namespace === 'adapter') {
        if (path.startsWith('.')) return {path: join(directory(importer), path), namespace};
        throw new Error('Invalid playground adapter import');
      }
      if (namespace === 'boot') {
        if (path === 'entry') return {path: entry, namespace: 'source'};
        if (path === 'upstream') return {path: upstream, namespace: 'source'};
        if (path === 'http') return {path: 'http/index.js', namespace: 'adapter'};
        if (path === 'init' || path === 'mount') return {path, namespace: 'boot'};
        if (path === 'adapter') return {path: mode + '/index.js', namespace: 'adapter'};
      }
      if (path.startsWith('.')) {
        const file = find(join(directory(importer), path));
        if (!file) throw new Error('Cannot resolve ' + path + ' from ' + importer);
        return {path: file, namespace: 'source'};
      }
      const name = path.replace(/^node:/, '');
      if (builtins.has(name) || path === 'node:sqlite') {
        if (mode !== 'node') throw new Error('Choose Node.js mode to use ' + path);
        return {path: 'node/' + name + '.js', namespace: 'adapter'};
      }
      if (path.startsWith('node:') || reserved.has(name.split('/')[0])) {
        throw new Error(path + ' needs the Offscript CLI.');
      }
      const parts = path.split('/');
      const pkg = parts.splice(0, path[0] === '@' ? 2 : 1).join('/');
      if (!/^(?:@[\w.~%-]+\/)?[\w.~-]+$/.test(pkg) || parts.includes('..')) {
        throw new Error('Unsupported package specifier ' + path);
      }
      const require = kind === 'require-call' || kind === 'require-resolve';
      for (let dir = directory(importer); ; dir = directory(dir)) {
        const root = (dir ? dir + '/' : '') + 'node_modules/' + pkg;
        const meta = manifest(root);
        if (meta) {
          let relative = parts.join('/');
          if (own(meta, 'exports')) {
            relative = exported(meta.exports, relative ? './' + relative : '.', require);
            if (!relative?.startsWith('./')) throw new Error(path + ' is not exported by ' + pkg);
          } else relative ||= (!require && meta.module) || meta.main || 'index.js';
          const target = join(root, relative);
          const file = target.startsWith(root + '/') && find(target);
          if (!file) throw new Error('Missing module ' + path + ' (' + target + ')');
          return {path: file, namespace: 'source'};
        }
        if (!dir) break;
      }
      // Discover real static imports through esbuild, never by scanning text.
      // Packages can only access dependencies installed from their manifests.
      if (missing && !importer.split('/').includes('node_modules')) {
        missing.add(pkg);
        return {path, external: true};
      }
      throw new Error('Cannot resolve ' + path + ' from ' + importer);
    };
  }

  async function asset(path) {
    if (!assets.has(path)) {
      const response = await fetch('playground-' + path);
      if (!response.ok) throw new Error('Could not load ' + path);
      assets.set(path, await response.text());
    }
    return assets.get(path);
  }

  function plugin(project, packages, missing, source, linked) {
    // Overlay the project without copying thousands of package file keys
    // into a new object at every edit.
    const read = name => own(project.files, name) ? project.files[name] : packages.files?.[name];
    const resolve = resolver(read, project, missing);
    // Side-effect imports finish before the entry's top-level fetch calls.
    const boot = {
      main: source,
      init: 'import {setup} from "adapter"; setup(__offscriptConfig);',
      mount: 'import {mount} from "http"; import app from "upstream"; mount(app);'
    };
    return {name: 'offscript', setup(build) {
      build.onResolve({filter: /.*/}, args => {
        if (args.kind === 'entry-point') return {path: 'main', namespace: 'boot'};
        const result = resolve(args);
        if (result.path === 'node/sqlite.js' && result.namespace === 'adapter') linked.sqlite = true;
        return result;
      });
      build.onLoad({filter: /.*/, namespace: 'boot'}, ({path}) => ({contents: boot[path]}));
      build.onLoad({filter: /.*/, namespace: 'adapter'}, async ({path}) => {
        if (assets.has(path)) return {contents: assets.get(path)};
        // Exclude adapter downloads from displayed time. Overlapping requests
        // form a single interval even when esbuild loads files in parallel.
        if (!linked.pending++) linked.pause = performance.now();
        const contents = await asset(path);
        if (!--linked.pending) linked.wait += performance.now() - linked.pause;
        return {contents};
      });
      build.onLoad({filter: /.*/, namespace: 'source'}, async ({path}) => {
        let contents = read(path);
        let loader = /\.[mc]?ts$/.test(path) ? 'ts' : path.match(/\.(json|tsx|jsx)$/)?.[1] || 'js';
        if (loader !== 'json' && contents.includes('import.meta')) {
          const url = 'file:///work/' + path.split('/').map(encodeURIComponent).join('/');
          const result = await esbuild.transform(contents, {
            loader, sourcefile: path, define: {'import.meta.url': JSON.stringify(url)}
          });
          contents = result.code;
          loader = 'js';
        }
        return {contents, loader};
      });
    }};
  }

  async function bundle(project, status) {
    const {mode, dependencies = {}} = project;
    const deps = Object.assign(Object.create(null), dependencies);
    const http = mode === 'http';
    const node = mode === 'node';
    const source = (node ? 'import "init";' : '') + (project.upstream ? 'import "mount";' : '') + (http ?
      'import {dispatch} from "adapter";import app from "entry";' +
      'const response=await dispatch(app,__offscriptConfig);' +
      '__offscriptReport({response});' : node ?
      'import "entry";import {changes} from "adapter";__offscriptReport({get changes(){return changes()}});' :
      'import "entry";__offscriptReport({});');
    // Fetch fixed adapter code before measuring the link. These URLs only
    // come from the playground distribution, never from the project.
    if (node) await Promise.all(['index', 'buffer', 'process'].map(n => asset('node/' + n + '.js')));
    if (http || project.upstream) await asset('http/index.js');
    let ms = 0;
    for (let pass = 0; pass < 2; pass++) {
      const missing = pass ? null : new Set();
      const packages = Object.keys(deps).length ? await offscriptPackages.install(deps, status) : {};
      status('Linking modules…');
      const linked = {sqlite: false, pending: 0, wait: 0};
      const start = performance.now();
      const result = await esbuild.build({
        entryPoints: ['main'],
        bundle: true, write: false, format: 'esm', platform: 'neutral', target: 'es2022',
        logLevel: 'silent', legalComments: 'none', charset: 'utf8',
        plugins: [plugin(project, packages, missing, source, linked)]
      });
      ms += performance.now() - start - linked.wait;
      if (missing?.size) {
        for (const name of missing) deps[name] ||= 'latest';
        continue;
      }
      const js = result.outputFiles[0].text;
      if (js.length > 768 * 1024) throw new Error('The linked program exceeds 768 KiB.');
      return {js, lock: packages.lock, ms, sqlite: linked.sqlite};
    }
  }

  async function initialize(saved) {
    importScripts('vendor/esbuild/browser.min.js', 'playground-packages.js');
    const wasmModule = saved || await loadModule('vendor/esbuild/esbuild');
    await esbuild.initialize({wasmModule, worker: false});
    // Exclude first-use startup from the script time, like the checker probe.
    await bundle({mode: 'script', entry: 'probe.ts', files: {'probe.ts': 'void 0;'}}, () => {});
    return wasmModule;
  }

  return {validate, bundle, initialize};
})();
