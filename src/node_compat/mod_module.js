// node:module — builtinModules, isBuiltin, and synchronous createRequire() for
// Node built-ins, JSON and host-resolved modules in a linked CLI runtime.
// Zero RegExp literals (runtime source rule).
import assertMod from 'node:assert';
import assertStrictMod from 'node:assert/strict';
import asyncHooksMod from 'node:async_hooks';
import bufferMod from 'node:buffer';
import childProcessMod from 'node:child_process';
import consoleMod from 'node:console';
import constantsMod from 'node:constants';
import cryptoMod from 'node:crypto';
import diagnosticsChannelMod from 'node:diagnostics_channel';
import dnsMod from 'node:dns';
import dnsPromisesMod from 'node:dns/promises';
import eventsMod from 'node:events';
import fsMod from 'node:fs';
import fsPromisesMod from 'node:fs/promises';
import httpMod from 'node:http';
import http2Mod from 'node:http2';
import httpsMod from 'node:https';
import inspectorMod from 'node:inspector';
import netMod from 'node:net';
import osMod from 'node:os';
import pathMod from 'node:path';
import pathPosixMod from 'node:path/posix';
import pathWin32Mod from 'node:path/win32';
import perfHooksMod from 'node:perf_hooks';
import processMod from 'node:process';
import punycodeMod from 'node:punycode';
import querystringMod from 'node:querystring';
import readlineMod from 'node:readline';
import readlinePromisesMod from 'node:readline/promises';
import sqliteMod from 'node:sqlite';
import streamMod from 'node:stream';
import streamConsumersMod from 'node:stream/consumers';
import streamPromisesMod from 'node:stream/promises';
import streamWebMod from 'node:stream/web';
import stringDecoderMod from 'node:string_decoder';
import timersMod from 'node:timers';
import timersPromisesMod from 'node:timers/promises';
import tlsMod from 'node:tls';
import ttyMod from 'node:tty';
import urlMod from 'node:url';
import utilMod from 'node:util';
import utilTypesMod from 'node:util/types';
import v8Mod from 'node:v8';
import vmMod from 'node:vm';
import wasiMod from 'node:wasi';
import workerThreadsMod from 'node:worker_threads';
import zlibMod from 'node:zlib';

const BUILTIN_MAP = new Map([
  ['assert', assertMod],
  ['assert/strict', assertStrictMod],
  ['async_hooks', asyncHooksMod],
  ['buffer', bufferMod],
  ['child_process', childProcessMod],
  ['console', consoleMod],
  ['constants', constantsMod],
  ['crypto', cryptoMod],
  ['diagnostics_channel', diagnosticsChannelMod],
  ['dns', dnsMod],
  ['dns/promises', dnsPromisesMod],
  ['events', eventsMod],
  ['fs', fsMod],
  ['fs/promises', fsPromisesMod],
  ['http', httpMod],
  ['http2', http2Mod],
  ['https', httpsMod],
  ['inspector', inspectorMod],
  ['net', netMod],
  ['os', osMod],
  ['path', pathMod],
  ['path/posix', pathPosixMod],
  ['path/win32', pathWin32Mod],
  ['perf_hooks', perfHooksMod],
  ['process', processMod],
  ['punycode', punycodeMod],
  ['querystring', querystringMod],
  ['readline', readlineMod],
  ['readline/promises', readlinePromisesMod],
  ['sqlite', sqliteMod],
  ['stream', streamMod],
  ['stream/consumers', streamConsumersMod],
  ['stream/promises', streamPromisesMod],
  ['stream/web', streamWebMod],
  ['string_decoder', stringDecoderMod],
  ['timers', timersMod],
  ['timers/promises', timersPromisesMod],
  ['tls', tlsMod],
  ['tty', ttyMod],
  ['url', urlMod],
  ['util', utilMod],
  ['util/types', utilTypesMod],
  ['v8', v8Mod],
  ['vm', vmMod],
  ['wasi', wasiMod],
  ['worker_threads', workerThreadsMod],
  ['zlib', zlibMod],
]);

export const builtinModules = Object.freeze([
  ...Array.from(BUILTIN_MAP.keys()),
  'module',
]);

export function isBuiltin(moduleName) {
  if (typeof moduleName !== 'string') return false;
  const bare = moduleName.startsWith('node:') ? moduleName.slice(5) : moduleName;
  return bare === 'module' || BUILTIN_MAP.has(bare);
}

function filenameToPath(filename) {
  if (filename === null || filename === undefined) return null;
  let pathStr = null;
  if (typeof filename === 'string') {
    if (filename.startsWith('file:')) {
      try { pathStr = urlMod.fileURLToPath(filename); } catch (_) { return null; }
    } else {
      pathStr = filename;
    }
  } else if (typeof filename === 'object' && typeof filename.href === 'string' && filename.protocol === 'file:') {
    try { pathStr = urlMod.fileURLToPath(filename); } catch (_) { return null; }
  }
  if (!pathStr) return null;
  return pathStr;
}

function resolveJsonPath(baseDir, id) {
  if (!id.endsWith('.json')) return null;
  if (id.startsWith('/')) return pathMod.posix.resolve(id);
  if ((id.startsWith('./') || id.startsWith('../')) && baseDir !== null) {
    return pathMod.posix.resolve(baseDir, id);
  }
  return null;
}

export function createRequire(filename) {
  const referrer = filenameToPath(filename);
  const baseDir = referrer === null ? null : pathMod.posix.dirname(referrer);
  let paths;
  let cacheCount = 0;
  function resolveFile(id) {
    if (paths && paths[id] !== undefined) return paths[id];
    const jsonPath = resolveJsonPath(baseDir, id);
    if (jsonPath !== null) return jsonPath;
    if (referrer === null || typeof __es.module_host !== 'function') return null;
    const path = __es.module_host(4, referrer, id);
    if (typeof path !== 'string' || !path.startsWith('/')) return null;
    return path;
  }
  function cache(id, path, record) {
    if (cacheCount >= 1024) return;
    if (!paths) paths = Object.create(null);
    paths[id] = path;
    requireFn.cache[path] = record;
    cacheCount++;
  }
  function requireFn(id) {
    if (typeof id !== 'string') {
      const err = new TypeError(`The "id" argument must be of type string. Received ${typeof id}`);
      err.code = 'ERR_INVALID_ARG_TYPE';
      throw err;
    }
    const isNodePrefixed = id.startsWith('node:');
    const bare = isNodePrefixed ? id.slice(5) : id;
    if (bare === 'module') return Module;
    if (BUILTIN_MAP.has(bare)) return BUILTIN_MAP.get(bare);
    if (isNodePrefixed) {
      const err = new Error(`No such built-in module: ${id}`);
      err.code = 'ERR_UNKNOWN_BUILTIN_MODULE';
      throw err;
    }
    const path = resolveFile(id);
    if (path !== null) {
      const cached = requireFn.cache[path];
      if (cached !== undefined) return cached.exports;
      if (path.endsWith('.node')) {
        const err = new Error('Native addons are not supported');
        err.code = 'ERR_DLOPEN_FAILED';
        throw err;
      }
      if (!path.endsWith('.json')) {
        const ns = __es.module_host(5, path, referrer);
        const record = typeof ns.__offscript_cjs === 'function'
          ? ns.__offscript_cjs()
          : { id: path, filename: path, loaded: true, exports: ns };
        cache(id, path, record);
        return record.exports;
      }
      let text;
      try {
        text = fsMod.readFileSync(path, 'utf8');
      } catch (_) {
        text = null;
      }
      if (text !== null) {
        const parsed = JSON.parse(text);
        cache(id, path, { id: path, filename: path, loaded: true, exports: parsed });
        return parsed;
      }
    }
    const err = new Error(`Cannot find module '${id}'`);
    err.code = 'MODULE_NOT_FOUND';
    throw err;
  }
  requireFn.resolve = function resolve(id) {
    if (isBuiltin(id)) return id;
    if (typeof id === 'string') {
      const path = resolveFile(id);
      if (path !== null) {
        try {
          if (!path.endsWith('.json') || fsMod.existsSync(path)) return path;
        } catch (_) {}
      }
    }
    const err = new Error(`Cannot find module '${id}'`);
    err.code = 'MODULE_NOT_FOUND';
    throw err;
  };
  requireFn.resolve.paths = function paths() { return null; };
  requireFn.cache = Object.create(null);
  requireFn.extensions = Object.create(null);
  requireFn.main = undefined;
  return requireFn;
}

export function syncBuiltinESMExports() {}

export const constants = Object.freeze({
  compileCacheStatus: Object.freeze({
    FAILED: 0,
    ENABLED: 1,
    ALREADY_ENABLED: 2,
    DISABLED: 3,
  }),
});

export const globalPaths = [];

export class SourceMap {
  constructor(payload, lineLengths) {
    this.payload = payload;
    this._lineLengths = lineLengths;
  }
  findEntry() { return {}; }
  findOrigin() { return {}; }
}

let sourceMapsSupport = {
  enabled: false,
  nodeModules: false,
  generatedCode: false,
};

export function findSourceMap() { return undefined; }
export function getSourceMapsSupport() { return Object.assign({}, sourceMapsSupport); }
export function setSourceMapsSupport(enabled, options) {
  sourceMapsSupport.enabled = Boolean(enabled);
  if (options && typeof options === 'object') {
    if (options.nodeModules !== undefined) sourceMapsSupport.nodeModules = Boolean(options.nodeModules);
    if (options.generatedCode !== undefined) sourceMapsSupport.generatedCode = Boolean(options.generatedCode);
  }
}
export function enableCompileCache() {
  return { status: constants.compileCacheStatus.DISABLED, message: 'Compile cache is disabled in sandbox' };
}
export function flushCompileCache() {}
export function getCompileCacheDir() { return undefined; }
export function findPackageJSON() { return undefined; }
export function register() {}
export function registerHooks() { return { deregister() {} }; }
export function runMain() {}
export function stripTypeScriptTypes(code) { return String(code); }

export class Module {
  constructor(id = '', parent = null) {
    this.id = id;
    this.path = '';
    this.exports = {};
    this.parent = parent;
    this.filename = null;
    this.loaded = false;
    this.children = [];
  }
}

Module.builtinModules = builtinModules;
Module.isBuiltin = isBuiltin;
Module.createRequire = createRequire;
Module.syncBuiltinESMExports = syncBuiltinESMExports;
Module.constants = constants;
Module.globalPaths = globalPaths;
Module.SourceMap = SourceMap;
Module.findSourceMap = findSourceMap;
Module.getSourceMapsSupport = getSourceMapsSupport;
Module.setSourceMapsSupport = setSourceMapsSupport;
Module.enableCompileCache = enableCompileCache;
Module.flushCompileCache = flushCompileCache;
Module.getCompileCacheDir = getCompileCacheDir;
Module.findPackageJSON = findPackageJSON;
Module.register = register;
Module.registerHooks = registerHooks;
Module.runMain = runMain;
Module.stripTypeScriptTypes = stripTypeScriptTypes;
Module.Module = Module;

if (typeof __es !== 'undefined' && __es !== null && __es.node_core) {
  __es.node_core.getBuiltinModule = function getBuiltinModuleFromMap(bare) {
    return bare === 'module' ? Module : BUILTIN_MAP.get(bare);
  };
}

export default Module;
