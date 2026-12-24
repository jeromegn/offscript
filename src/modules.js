// Source Text Module Records (ECMA-262 16.2.1.6) for separately compiled
// module units; see docs/modules.md. Lowered into the runtime unit only.
//
// A module unit's top-level code calls __fsModuleRegister with its static
// record fields as JSON and a wrapper: the module body as a generator (an
// async generator with top-level await). Calling the wrapper performs
// InitializeEnvironment's declarations without running the body, and hands
// the new environment to the runtime; the first next() is ExecuteModule.
//
// JSON fields: k host key; r requested specifiers; i import entries
// [request, importName or null for a namespace, localKey]; l local exports
// [exportName, localKey]; x indirect exports [exportName, request,
// importName or null for `export * as`]; s star exports [request]; t whether
// the body has top-level await; d whether `export default` names a hoisted
// anonymous function, whose name becomes "default".
//
// dynamic::modules_source wraps the selected sections in one function, so
// these names stay off globalThis (tests/js/prelude_globals.js); the entry
// points programs, module units and bundles call are properties of the
// private __es object, as are the natives they compile and bind through.
var __fsModuleCompile = __es.module_compile;
// The host's own entry, which a bundle's or an embedder's replaced loader
// does not change: import.meta.url comes from it (__fsModuleMeta).
var __fsModuleHostCompile = __es.module_compile;
var __fsModuleLoadError = TypeError;
var __fsModuleNative = __es.module_native;
var __fsModuleParse = JSON.parse;
var __fsModuleObjectCreate = Object.create;
var __fsModuleMap = __fsModuleObjectCreate(null);
var __fsModuleAsyncOrder = 0;
var __fsModuleResult = null;
var __fsGeneratorNext = Object.getPrototypeOf(Object.getPrototypeOf((function* () {})())).next;
var __fsModuleSyntaxError = SyntaxError;
var __fsModuleDefineProperty = Object.defineProperty;
var __fsModuleAmbiguous = {};

// HostGetImportMetaProperties: the CLI gives file modules their `file:`
// URL; Test262 gives nothing.
var __fsModuleFileUrls = false;
var __fsModuleUrlBase = '';
// Keys are absolute paths, or (in a bundle) paths relative to `base`.
function __fsModuleSetFileUrls(base) {
  __fsModuleFileUrls = true;
  if (base !== undefined) __fsModuleUrlBase = base;
}
function __fsModulePush(list, value) {
  __es.define_array_data_property(list, list.length, value);
}

function __fsModulePop(list) {
  var value = list[list.length - 1];
  list.length = list.length - 1;
  return value;
}

// A key-less unit's record names its bindings: their keys are their
// names' offsets in this store (native 5).
function __fsModuleBindingKeys(d) {
  var i;
  for (i = 0; i < d.i.length; i++) d.i[i][2] = __fsModuleNative(5, d.i[i][2]);
  for (i = 0; i < d.l.length; i++) d.l[i][1] = __fsModuleNative(5, d.l[i][1]);
  if (d.d) d.d = __fsModuleNative(5, d.d);
  if (d.m) d.m = __fsModuleNative(5, d.m);
  if (d.q) d.q = __fsModuleNative(5, d.q);
}

function __fsModuleRegister(info, wrapper) {
  var d = __fsModuleParse(info);
  var m = __fsModuleObjectCreate(null);
  // A unit cached by its text alone has no key: the host gives the record
  // the key it was loaded under (src/units/module_cache.rs).
  if (d.k === '') __fsModuleBindingKeys(d);
  m.key = d.k !== '' ? d.k : __fsModuleNative(4); m.requests = d.r; m.attributes = d.a; m.imports = d.i; m.local = d.l; m.indirect = d.x;
  m.star = d.s; m.tla = d.t; m.status = 0; m.loaded = __fsModuleObjectCreate(null);
  m.dfsIndex = -1; m.dfsAncestor = -1; m.cycleRoot = null; m.asyncEvaluation = false;
  m.asyncOrder = 0; m.pending = 0; m.asyncParents = []; m.error = undefined;
  m.hasError = false; m.capability = null; m.namespace = null;
  // InitializeEnvironment's declarations: the wrapper's prologue creates the
  // environment and the hoisted functions, then stops.
  m.generator = wrapper();
  m.env = __fsModuleNative(0);
  if (d.m) __fsModuleNative(2, m.env, d.m, __fsModuleMeta(m.key));
  if (d.q) __fsModuleNative(2, m.env, d.q, m.key);
  if (d.d) {
    __fsModuleDefineProperty(__fsModuleNative(3, m.env, d.d), 'name', {value: 'default', configurable: true});
  }
  __fsModuleMap[m.key] = m;
  return m;
}

// Status: 0 new, 1 unlinked, 2 linking, 3 linked, 4 evaluating,
// 5 evaluating-async, 6 evaluated.
// What HostLoadImportedModule gave: the record a compiled unit registered,
// the key of one already in the map, or, for a string that names no record,
// the host's load failure (Host::load_module), a TypeError.
function __fsModuleLoaded(result) {
  if (typeof result !== 'string') {
    // Native binary answers and compiled JS units are private null-prototype
    // records. A source exists only on the binary record; no prototype read
    // or extra call/allocation is needed for an ordinary JS module answer.
    if (result.source !== undefined) {
      if (result.uncached !== true) __fsModuleMap[result.key] = result;
      if (result.status < 0) throw result.error;
    }
    return result;
  }
  var m = __fsModuleMap[result];
  if (m === undefined) throw new __fsModuleLoadError(result);
  if (m.status < 0) throw m.error;
  return m;
}

function __fsModuleLoad(m, compile) {
  if (m.loadFailed) throw m.error;
  // Reuse the existing DFS slot as an immediate active-load marker. Numeric
  // DFS indices are assigned at linking; no extra per-record field or catch
  // region is needed on this recursive successful path.
  m.dfsIndex = true;
  if (m.source !== undefined && m.requests === undefined) {
    // A genuine Wasm cyclic module record. Source-phase loads materialize
    // neither its environment nor its dependency graph.
    var metadata = __fsModuleNative(9, m.bridge, 4, m.source), info = metadata[0];
    m.exportBindings = metadata[1];
    m.requests = []; m.wasmImports = []; m.local = []; m.indirect = []; m.star = []; m.imports = [];
    m.loaded = __fsModuleObjectCreate(null); m.wasmNames = __fsModuleObjectCreate(null);
    m.tla = false; m.namespace = null; m.instance = undefined;
    m.capability = null; m.cycleRoot = null; m.hasError = false; m.error = undefined;
    m.asyncEvaluation = false; m.asyncParents = []; m.pending = 0;
    m.exportInfo = info.exports;
    var requestIds = __fsModuleObjectCreate(null);
    for (var b = 0; b < info.imports.length; b++) {
      var item = info.imports[b], request = requestIds[item.module];
      if (request === undefined) {
        request = m.requests.length; requestIds[item.module] = request; __fsModulePush(m.requests, item.module);
      }
      __fsModulePush(m.wasmImports, [request, item.name]);
    }
    for (b = 0; b < info.exports.length; b++) {
      var name = info.exports[b].name, key = b + 1;
      __fsModulePush(m.local, [name, key]); m.wasmNames[key] = name;
    }
    m.env = __fsModuleNative(6, m.local);
  }
  if (m.sourceImports !== undefined) {
    var sources = m.sourceImports;
    for (var j = 0; j < sources.length; j++) {
      var entry = sources[j], flags = entry[1];
      if (flags === 3) throw new __fsModuleSyntaxError('Unsupported import attribute');
      if (flags === 4) throw new __fsModuleLoadError('Unsupported module type');
      var source = __fsModuleLoaded(compile(7 | ((flags | 16) << 8), m.key, entry[0]));
      if (source.source === undefined) throw new __fsModuleSyntaxError('This module has no source phase');
      entry[3] = source.source;
    }
  }
  var requests = m.requests;
  for (var i = 0; i < requests.length; i++) {
    if (i in m.loaded) continue;
    var specifier = requests[i];
    // A request's import attributes (src/module_units.rs attribute_flags).
    var flags = m.attributes === undefined ? 0 : m.attributes[i];
    if (flags === 3) throw new __fsModuleSyntaxError('Unsupported import attribute');
    if (flags === 4) throw new __fsModuleTypeError('Unsupported module type');
    var loaded = __fsModuleLoaded(compile(7 | (flags << 8), m.key, specifier));
    m.loaded[i] = loaded;
    if (loaded.status === 0) {
      loaded.status = 1;
      __fsModuleLoad(loaded, compile);
    }
  }
  m.dfsIndex = false;
}

function __fsModuleImported(m, request) {
  return m.loaded[request];
}

function __fsModuleResolve(m, name, set) {
  for (var i = 0; i < set.length; i += 2) {
    if (set[i] === m && set[i + 1] === name) return null;
  }
  __fsModulePush(set, m); __fsModulePush(set, name);
  var local = m.local;
  for (i = 0; i < local.length; i++) {
    if (local[i][0] === name) {
      if (local[i].length === 3 && local[i][2] === true) return [m, local[i][1], true];
      return [m, local[i][1]];
    }
  }
  var indirect = m.indirect;
  for (i = 0; i < indirect.length; i++) {
    var e = indirect[i];
    if (e[0] === name) {
      var imported = __fsModuleImported(m, e[1]);
      if (e[2] === null) return [imported, null];
      return __fsModuleResolve(imported, e[2], set);
    }
  }
  if (name === 'default') return null;
  var star = null, stars = m.star;
  for (i = 0; i < stars.length; i++) {
    var resolution = __fsModuleResolve(__fsModuleImported(m, stars[i]), name, set);
    if (resolution === __fsModuleAmbiguous) return resolution;
    if (resolution !== null) {
      if (star === null) star = resolution;
      else if (resolution[0] !== star[0] || resolution[1] !== star[1]) return __fsModuleAmbiguous;
    }
  }
  return star;
}

function __fsModuleExportedNames(m, seen) {
  for (var i = 0; i < seen.length; i++) if (seen[i] === m) return [];
  __fsModulePush(seen, m);
  var names = [];
  for (i = 0; i < m.local.length; i++) __fsModulePush(names, m.local[i][0]);
  for (i = 0; i < m.indirect.length; i++) __fsModulePush(names, m.indirect[i][0]);
  for (i = 0; i < m.star.length; i++) {
    var starNames = __fsModuleExportedNames(__fsModuleImported(m, m.star[i]), seen);
    for (var j = 0; j < starNames.length; j++) {
      var n = starNames[j];
      if (n === 'default') continue;
      var found = false;
      for (var k = 0; k < names.length; k++) if (names[k] === n) { found = true; break; }
      if (!found) __fsModulePush(names, n);
    }
  }
  return names;
}

function __fsModuleUnresolvable(name) {
  throw new __fsModuleSyntaxError("The requested module does not provide an export named '" + name + "'");
}

function __fsModuleInitialize(m) {
  if (m.wasmImports !== undefined) {
    for (var w = 0; w < m.wasmImports.length; w++) {
      var wasmImport = m.wasmImports[w];
      var wasmResolution = __fsModuleResolve(__fsModuleImported(m, wasmImport[0]), wasmImport[1], []);
      if (wasmResolution === null || wasmResolution === __fsModuleAmbiguous) __fsModuleUnresolvable(wasmImport[1]);
    }
  }
  if (m.sourceImports !== undefined) {
    for (var s = 0; s < m.sourceImports.length; s++) {
      var source = m.sourceImports[s];
      __fsModuleNative(2, m.env, source[2], source[3]);
    }
  }
  for (var i = 0; i < m.indirect.length; i++) {
    var e = m.indirect[i];
    if (e[2] === null) continue;
    var resolution = __fsModuleResolve(m, e[0], []);
    if (resolution === null || resolution === __fsModuleAmbiguous) __fsModuleUnresolvable(e[0]);
  }
  for (i = 0; i < m.imports.length; i++) {
    var entry = m.imports[i], imported = __fsModuleImported(m, entry[0]);
    if (entry[1] === null) {
      __fsModuleNative(2, m.env, entry[2], __fsModuleNamespace(imported));
      continue;
    }
    resolution = __fsModuleResolve(imported, entry[1], []);
    if (resolution === null || resolution === __fsModuleAmbiguous) __fsModuleUnresolvable(entry[1]);
    if (resolution[1] === null) __fsModuleNative(2, m.env, entry[2], __fsModuleNamespace(resolution[0]));
    else __fsModuleNative(resolution.length === 3 ? 10 : 1, m.env, entry[2], resolution[0].env, resolution[1]);
  }
}

function __fsModuleLinkInner(m, stack, index) {
  if (m.loadFailed) throw m.error;
  if (m.status >= 2) return index;
  m.status = 2; m.dfsIndex = index; m.dfsAncestor = index; index++;
  __fsModulePush(stack, m);
  for (var i = 0; i < m.requests.length; i++) {
    var required = __fsModuleImported(m, i);
    index = __fsModuleLinkInner(required, stack, index);
    if (required.status === 2 && required.dfsAncestor < m.dfsAncestor) m.dfsAncestor = required.dfsAncestor;
  }
  __fsModuleInitialize(m);
  if (m.dfsAncestor === m.dfsIndex) {
    while (true) {
      var done = __fsModulePop(stack);
      done.status = 3;
      if (done === m) break;
    }
  }
  return index;
}

function __fsModuleLink(m, failure, loadFailed, compile) {
  if (loadFailed) {
    // Only the still-active DFS ancestry failed. Completed siblings remain
    // valid records that another entry can link and evaluate independently.
    while (m !== undefined) {
      m.loadFailed = true; m.hasError = true; m.error = failure;
      m.status = 6; m.cycleRoot = null; m.capability = null;
      var next = undefined;
      if (m.loaded !== undefined) for (var j = 0; j < m.requests.length; j++) {
        var required = m.loaded[j];
        if (required !== undefined && required.dfsIndex === true && !required.loadFailed) { next = required; break; }
      }
      m.dfsIndex = false;
      m = next;
    }
    return;
  }
  var stack = [];
  try {
    if (m.status === 0) { m.status = 1; __fsModuleLoad(m, compile || __fsModuleCompile); }
    __fsModuleLinkInner(m, stack, 0);
  } catch (error) {
    if (m.dfsIndex === true) __fsModuleLink(m, error, true);
    for (var i = 0; i < stack.length; i++) stack[i].status = 1;
    throw error;
  }
}

function __fsModuleExecute(m) {
  if (m.wasmImports !== undefined) {
    var values = [];
    for (var i = 0; i < m.wasmImports.length; i++) {
      var item = m.wasmImports[i];
      var resolution = __fsModuleResolve(__fsModuleImported(m, item[0]), item[1], []);
      var imported = resolution[0], value;
      if (resolution[1] !== null && imported.wasmImports !== undefined) {
        // Wasm-to-Wasm imports use the actual external value, including
        // Global addresses (even v128), rather than the JS binding's value.
        if (imported.instance === undefined) __fsModuleNative(9, m.bridge, 5);
        var exports = __fsModuleNative(9, m.bridge, 1, imported.instance);
        value = exports[imported.wasmNames[resolution[1]]];
      } else {
        value = __fsModuleBindingValue(resolution);
      }
      __fsModulePush(values, value);
    }
    m.instance = __fsModuleNative(9, m.bridge, 0, m.source, values);
    var raw = __fsModuleNative(9, m.bridge, 1, m.instance);
    for (i = 0; i < m.exportInfo.length; i++) {
      var entry = m.exportInfo[i], key = m.local[i][1];
      value = raw[entry.name];
      if (entry.kind === 'global' && m.globalObjects === undefined) {
        // The proposal leaves unrepresentable globals uninitialized (TDZ).
        if (m.exportBindings[i] < 0) continue;
        if (m.exportBindings[i] === 1) {
          if (m.globalGetter === undefined) m.globalGetter = __fsModuleNative(9, m.bridge, 3);
          __fsModuleNative(8, m.env, key, m.globalGetter, value);
        } else {
          __fsModuleNative(2, m.env, key, __fsModuleNative(9, m.bridge, 2, value));
        }
      } else {
        __fsModuleNative(2, m.env, key, value);
      }
    }
    return;
  }
  __es.call1(__fsGeneratorNext, m.generator, undefined);
}

function __fsModuleEvaluateInner(m, stack, index) {
  if (m.status >= 5) {
    if (m.hasError) throw m.error;
    return index;
  }
  if (m.status === 4) return index;
  m.status = 4; m.dfsIndex = index; m.dfsAncestor = index; m.pending = 0; index++;
  __fsModulePush(stack, m);
  for (var i = 0; i < m.requests.length; i++) {
    var required = __fsModuleImported(m, i);
    index = __fsModuleEvaluateInner(required, stack, index);
    if (required.status === 4) {
      if (required.dfsAncestor < m.dfsAncestor) m.dfsAncestor = required.dfsAncestor;
    } else {
      required = required.cycleRoot;
      if (required.hasError) throw required.error;
    }
    if (required.asyncEvaluation) {
      m.pending++;
      __fsModulePush(required.asyncParents, m);
    }
  }
  if (m.pending > 0 || m.tla) {
    m.asyncEvaluation = true;
    m.asyncOrder = ++__fsModuleAsyncOrder;
    if (m.pending === 0) __fsModuleExecuteAsync(m);
  } else {
    __fsModuleExecute(m);
  }
  if (m.dfsAncestor === m.dfsIndex) {
    while (true) {
      var done = __fsModulePop(stack);
      done.status = done.asyncEvaluation ? 5 : 6;
      done.cycleRoot = m;
      if (done === m) break;
    }
  }
  return index;
}

function __fsModuleEvaluate(m) {
  // A module whose evaluation threw has no cycle root; its own capability
  // (or a new one) rejects with its error again.
  if (m.status >= 5 && m.cycleRoot !== null) m = m.cycleRoot;
  if (m.capability !== null) return m.capability;
  var stack = [], promise = __es.promise_new();
  m.capability = promise;
  try {
    __fsModuleEvaluateInner(m, stack, 0);
  } catch (error) {
    for (var i = 0; i < stack.length; i++) {
      stack[i].status = 6; stack[i].error = error; stack[i].hasError = true;
    }
    __es.promise_reject(promise, error);
    return promise;
  }
  if (!m.asyncEvaluation) __es.promise_fulfill(promise, undefined);
  return promise;
}

// Test262 and CLI entry: load and link the entry module (errors here are the
// resolution phase), then evaluate it.
function __fsModuleLinkEntry(path, source) {
  var m = __fsModuleCompile(6, path, source);
  __fsModuleLink(m);
  __fsModuleResult = m;
}

function __fsModuleEvaluateEntry() {
  __fsModuleResult = __fsModuleEvaluate(__fsModuleResult);
}

function __fsModuleCheck() {
  var p = __fsModuleResult;
  if (p !== null && __es.promise_state(p) === 2) throw __es.promise_result(p);
}

__es.module_register = __fsModuleRegister;
__es.module_parse = __fsModuleParse;
__es.module_map = __fsModuleMap;
__es.module_set_file_urls = __fsModuleSetFileUrls;
__es.module_link_entry = __fsModuleLinkEntry;
__es.module_evaluate_entry = __fsModuleEvaluateEntry;
__es.module_check = __fsModuleCheck;
// A bundle's loader replaces the host compiler and may delegate to it.
__es.module_set_compile = function (compile) {
  var previous = __fsModuleCompile;
  __fsModuleCompile = compile;
  return previous;
};

//#section meta
var __fsModuleEncodeURI = encodeURI;
var __fsModuleSplit = String.prototype.split;
var __fsModuleJoin = Array.prototype.join;
function __fsModuleEscape(text, character, escape) {
  return __es.call1(__fsModuleJoin, __es.call1(__fsModuleSplit, text, character), escape);
}
function __fsModuleMeta(key) {
  var meta = __fsModuleObjectCreate(null);
  // The url the host answered with (Host::load_module), if any. A whole
  // bundle has no host compiler, and a host that refuses ModuleLoad (a
  // browser still on its own loader, which sets the url itself) refuses
  // this request too.
  var url = '';
  if (typeof __fsModuleHostCompile === 'function') {
    try { url = __fsModuleHostCompile(7 | (8 << 8), key, ''); } catch (_) { url = ''; }
  }
  if (typeof url === 'string' && url !== '') {
    meta.url = url;
  } else if (__fsModuleFileUrls && key.indexOf(':') < 0) {
    var path = key.charAt(0) === '/' ? key : __fsModuleUrlBase + key;
    meta.url = 'file://' + __fsModuleEscape(__fsModuleEscape(__fsModuleEncodeURI(path), '#', '%23'), '?', '%3F');
  }
  return meta;
}

//#section namespace
function __fsModuleNamespace(m) {
  if (m.namespace !== null) return m.namespace;
  var names = __fsModuleExportedNames(m, []), exports = [];
  for (var i = 0; i < names.length; i++) {
    var resolution = __fsModuleResolve(m, names[i], []);
    if (resolution !== null && resolution !== __fsModuleAmbiguous) {
      __fsModulePush(exports, names[i]);
      __fsModulePush(exports, resolution);
    }
  }
  m.namespace = __fsModuleNamespaceCreate(exports);
  if (m.wasmImports !== undefined) __fsModuleNative(9, m.bridge, 6, m.namespace, m);
  return m.namespace;
}

var __fsModuleProxy = Proxy;
// The prototype of every namespace handler: a brand util.types (node_compat
// runtimes only) uses to tell namespaces from other Proxies.
var __fsModuleNamespaceHandler = __fsModuleObjectCreate(null);
if (typeof __es.node_namespace_brand === 'function') __es.node_namespace_brand(__fsModuleNamespaceHandler);
var __fsModulePreventExtensions = Object.preventExtensions;
var __fsModuleToStringTag = Symbol.toStringTag;
var __fsModuleSort = Array.prototype.sort;

function __fsModuleBinding(exports, key) {
  if (typeof key !== 'string') return null;
  for (var i = 0; i < exports.length; i += 2) if (exports[i] === key) return exports[i + 1];
  return null;
}

function __fsModuleBindingValue(resolution) {
  if (resolution[1] === null) return __fsModuleNamespace(resolution[0]);
  return __fsModuleNative(3, resolution[0].env, resolution[1]);
}

// 10.4.6: the export names in code unit order, data properties that are
// writable, enumerable and not configurable, read live; no prototype; never
// extensible; @@toStringTag "Module".
function __fsModuleNamespaceCreate(exports) {
  var names = [];
  for (var i = 0; i < exports.length; i += 2) __fsModulePush(names, exports[i]);
  __es.call1(__fsModuleSort, names, function (a, b) { return a < b ? -1 : a > b ? 1 : 0; });
  var target = __fsModuleObjectCreate(null);
  for (i = 0; i < names.length; i++) {
    __fsModuleDefineProperty(target, names[i], {value: undefined, writable: true, enumerable: true, configurable: false});
  }
  __fsModuleDefineProperty(target, __fsModuleToStringTag, {value: 'Module', writable: false, enumerable: false, configurable: false});
  __fsModulePreventExtensions(target);
  var handler = __fsModuleObjectCreate(__fsModuleNamespaceHandler);
  handler.get = function (t, key, receiver) {
    var resolution = __fsModuleBinding(exports, key);
    if (resolution === null) return typeof key === 'symbol' ? t[key] : undefined;
    return __fsModuleBindingValue(resolution);
  };
  handler.set = function () { return false; };
  handler.has = function (t, key) {
    if (typeof key === 'symbol') return key in t;
    return __fsModuleBinding(exports, key) !== null;
  };
  handler.deleteProperty = function (t, key) {
    if (typeof key === 'symbol') return delete t[key];
    return __fsModuleBinding(exports, key) === null;
  };
  handler.getOwnPropertyDescriptor = function (t, key) {
    if (typeof key === 'symbol') return __fsModuleOwnDescriptor(t, key);
    var resolution = __fsModuleBinding(exports, key);
    if (resolution === null) return undefined;
    return {value: __fsModuleBindingValue(resolution), writable: true, enumerable: true, configurable: false};
  };
  handler.defineProperty = function (t, key, desc) {
    if (typeof key === 'symbol') return __fsModuleDefineOrdinary(t, key, desc);
    var resolution = __fsModuleBinding(exports, key);
    if (resolution === null) return false;
    if ('configurable' in desc && desc.configurable) return false;
    if ('enumerable' in desc && !desc.enumerable) return false;
    if ('get' in desc || 'set' in desc) return false;
    if ('writable' in desc && !desc.writable) return false;
    if ('value' in desc) return __fsModuleSameValue(desc.value, __fsModuleBindingValue(resolution));
    return true;
  };
  handler.ownKeys = function () {
    var keys = [];
    for (var i = 0; i < names.length; i++) __fsModulePush(keys, names[i]);
    __fsModulePush(keys, __fsModuleToStringTag);
    return keys;
  };
  handler.getPrototypeOf = function () { return null; };
  handler.setPrototypeOf = function (t, proto) { return proto === null; };
  handler.isExtensible = function () { return false; };
  handler.preventExtensions = function () { return true; };
  return new __fsModuleProxy(target, handler);
}

var __fsModuleOwnDescriptorIntrinsic = Object.getOwnPropertyDescriptor;
function __fsModuleOwnDescriptor(t, key) { return __fsModuleOwnDescriptorIntrinsic(t, key); }
var __fsModuleReflectDefine = Reflect.defineProperty;
function __fsModuleDefineOrdinary(t, key, desc) { return __fsModuleReflectDefine(t, key, desc); }
var __fsModuleObjectIs = Object.is;
function __fsModuleSameValue(a, b) { return __fsModuleObjectIs(a, b); }

//#section async
var __fsAsyncGeneratorNext = Object.getPrototypeOf(Object.getPrototypeOf((async function* () {})())).next;
function __fsModuleExecuteAsync(m) {
  var promise = __es.call1(__fsAsyncGeneratorNext, m.generator, undefined);
  __es.promise_await_callbacks(promise, function () { __fsModuleAsyncFulfilled(m); },
                 function (error) { __fsModuleAsyncRejected(m, error); });
}

function __fsModuleGather(m, list) {
  var parents = m.asyncParents;
  for (var i = 0; i < parents.length; i++) {
    var parent = parents[i], present = false;
    for (var j = 0; j < list.length; j++) if (list[j] === parent) { present = true; break; }
    if (present || parent.cycleRoot.hasError) continue;
    parent.pending--;
    if (parent.pending === 0) {
      __fsModulePush(list, parent);
      if (!parent.tla) __fsModuleGather(parent, list);
    }
  }
}

function __fsModuleAsyncFulfilled(m) {
  if (m.status === 6) return;
  m.asyncEvaluation = false;
  m.status = 6;
  if (m.capability !== null) __es.promise_fulfill(m.capability, undefined);
  var list = [];
  __fsModuleGather(m, list);
  // In the order the modules became async-evaluating.
  for (var i = 1; i < list.length; i++) {
    var item = list[i], j = i - 1;
    while (j >= 0 && list[j].asyncOrder > item.asyncOrder) { list[j + 1] = list[j]; j--; }
    list[j + 1] = item;
  }
  for (i = 0; i < list.length; i++) {
    var next = list[i];
    if (next.status === 6) continue;
    if (next.tla) { __fsModuleExecuteAsync(next); continue; }
    try {
      __fsModuleExecute(next);
    } catch (error) {
      __fsModuleAsyncRejected(next, error);
      continue;
    }
    next.asyncEvaluation = false;
    next.status = 6;
    if (next.capability !== null) __es.promise_fulfill(next.capability, undefined);
  }
}

function __fsModuleAsyncRejected(m, error) {
  if (m.status === 6) return;
  m.error = error; m.hasError = true; m.status = 6;
  // The module's own capability rejects before its parents' (steps 9-10).
  if (m.capability !== null) __es.promise_reject(m.capability, error);
  var parents = m.asyncParents;
  for (var i = 0; i < parents.length; i++) __fsModuleAsyncRejected(parents[i], error);
}

//#section import
// import() (16.2.1.11 EvaluateImportCall, ContinueDynamicImport). Scripts
// pass an undefined referrer and resolve against the host's script key.
var __fsModuleScriptReferrer = undefined;
var __fsModuleTypeError = TypeError;
function __fsModuleSetReferrer(key) { __fsModuleScriptReferrer = key; }

var __fsModuleKeys = Object.keys;

// The import attributes of import()'s options: only `type` is supported, as
// "json" (1) or "text" (2); the result is the load kind's flags.
function __fsModuleAttributes(options) {
  if (options === undefined) return 0;
  if (options === null || (typeof options !== 'object' && typeof options !== 'function')) {
    throw new __fsModuleTypeError('import() options must be an object');
  }
  var attributes = options.with;
  if (attributes === undefined) return 0;
  if (attributes === null || (typeof attributes !== 'object' && typeof attributes !== 'function')) {
    throw new __fsModuleTypeError('import() options.with must be an object');
  }
  var keys = __fsModuleKeys(attributes), type = undefined, unsupported = false;
  for (var i = 0; i < keys.length; i++) {
    var value = attributes[keys[i]];
    if (typeof value !== 'string') throw new __fsModuleTypeError('Import attribute values must be strings');
    if (keys[i] === 'type') type = value; else unsupported = true;
  }
  if (unsupported) throw new __fsModuleSyntaxError('Unsupported import attribute');
  if (type === undefined) return 0;
  if (type === 'json') return 1;
  if (type === 'text') return 2;
  throw new __fsModuleTypeError('Unsupported module type ' + type);
}

function __fsModuleImport(referrer, specifier, options, phase) {
  var promise = __es.promise_new();
  try {
    var text = `${specifier}`;
    var flags = __fsModuleAttributes(options) | (phase === 16 ? 16 : 0);
    var key = referrer === undefined ? __fsModuleScriptReferrer : referrer;
    if (key === undefined) throw new __fsModuleTypeError('Cannot resolve ' + text + ' without a referrer');
    var m = __fsModuleLoaded(__fsModuleCompile(7 | (flags << 8), key, text));
    phase = phase === 16;
    if (!phase && m.status === 0) {
      m.status = 1;
      __fsModuleLoad(m, __fsModuleCompile);
    }
  } catch (error) {
    if (m !== undefined && m.dfsIndex === true) __fsModuleLink(m, error, true);
    __es.promise_reject(promise, error);
    return promise;
  }
  // ContinueDynamicImport links and evaluates in a reaction to the loading
  // promise, never during the caller's own evaluation.
  var loaded = __es.promise_new();
  __es.promise_fulfill(loaded, phase);
  __es.promise_await_callbacks(loaded, function (sourcePhase) {
    var evaluation;
    try {
      if (sourcePhase) {
        if (m.source === undefined) throw new __fsModuleSyntaxError('This module has no source phase');
        __es.promise_resolve(promise, m.source);
        return;
      }
      if (m.status === 1) __fsModuleLink(m);
      evaluation = __fsModuleEvaluate(m);
    } catch (error) {
      __es.promise_reject(promise, error);
      return;
    }
    __es.promise_await_callbacks(evaluation, function () {
      var namespace;
      try { namespace = __fsModuleNamespace(m); } catch (error) { __es.promise_reject(promise, error); return; }
      __es.promise_resolve(promise, namespace);
    }, function (error) { __es.promise_reject(promise, error); });
  }, function (error) { __es.promise_reject(promise, error); });
  return promise;
}

__es.module_set_referrer = __fsModuleSetReferrer;
__es.module_import = __fsModuleImport;

// Module scripts for an embedding host (embedding::import_module and
// settled_module_entries, through the runtime's fs_module_host):
// operation 0 runs the module script `argument` names (a specifier the
// host's loader resolves from the script referrer): HTML's "run a module
// script", loading, linking and evaluating the graph now (not in a
// reaction, as import() does) and then a microtask checkpoint. It returns
// true when the evaluation fulfilled, false while it is pending (top-level
// await), or the error's text. Pending entries are reported once they
// settle: operation 1 gives the next one's specifier (undefined when there
// is none) and operation 2 its result, as operation 0's.
var __fsModuleEntriesSettled = [];
var __fsModuleSettledResult = true;
var __fsModuleString = String;
function __fsModuleErrorText(error) {
  try { return __fsModuleString(error); } catch (_) { return 'Error'; }
}
function __fsModuleEntryResult(promise) {
  var state = __es.promise_state(promise);
  if (state === 1) return true;
  if (state === 2) return __fsModuleErrorText(__es.promise_result(promise));
  return false;
}
function __fsModuleRunEntry(specifier) {
  var promise;
  try {
    var key = __fsModuleScriptReferrer === undefined ? '' : __fsModuleScriptReferrer;
    var m = __fsModuleLoaded(__fsModuleCompile(7, key, `${specifier}`));
    if (m.status <= 1) __fsModuleLink(m);
    promise = __fsModuleEvaluate(m);
  } catch (error) {
    __es.promise_drain();
    return __fsModuleErrorText(error);
  }
  __es.promise_drain();
  var result = __fsModuleEntryResult(promise);
  if (result === false) {
    var entry = [specifier, promise];
    __es.promise_await_callbacks(promise, function () { __fsModuleEntrySettled(entry); },
      function () { __fsModuleEntrySettled(entry); });
  }
  return result;
}
function __fsModuleEntrySettled(entry) {
  __fsModulePush(__fsModuleEntriesSettled, entry);
}
__es.module_host = function (operation, argument, specifier) {
  if (operation === 0) return __fsModuleRunEntry(argument);
  if (operation === 1) {
    if (__fsModuleEntriesSettled.length === 0) return undefined;
    var entry = __fsModuleEntriesSettled[0];
    for (var i = 1; i < __fsModuleEntriesSettled.length; i++) __fsModuleEntriesSettled[i - 1] = __fsModuleEntriesSettled[i];
    __fsModuleEntriesSettled.length = __fsModuleEntriesSettled.length - 1;
    __fsModuleSettledResult = __fsModuleEntryResult(entry[1]);
    return entry[0];
  }
  // createRequire in a linked CLI script resolves files outside the checked
  // graph through the host's loader, including transitive package imports.
  if (operation === 4) {
    if (typeof __fsModuleHostCompile !== 'function') return '';
    return __fsModuleHostCompile(7 | (32 << 8), argument, specifier);
  }
  if (operation === 3 || operation === 5) {
    var compile = operation === 5 ? __fsModuleHostCompile : __fsModuleCompile;
    var m = __fsModuleLoaded(compile(operation === 5 ? 7 | (64 << 8) : 7,
      operation === 5 ? specifier : '', `${argument}`));
    if (m.status <= 1) __fsModuleLink(m, undefined, false, compile);
    if (operation === 5 && !m.syncChecked) {
      // A synchronous require must reject an async graph before any of its
      // bodies run, even if a prior import already evaluated it. After a
      // successful walk the linked edges cannot change. Mark each record so
      // shared dependencies are visited only once per realm.
      var seen = __fsModuleObjectCreate(null), graph = [m];
      seen[m.key] = true;
      for (var j = 0; j < graph.length; j++) {
        var record = graph[j];
        if (record.tla) {
          var error = new Error('Cannot require a module graph with top-level await');
          error.code = 'ERR_REQUIRE_ASYNC_MODULE';
          throw error;
        }
        for (var i = 0; i < record.requests.length; i++) {
          var dependency = record.loaded[i];
          if (dependency.syncChecked || seen[dependency.key]) continue;
          seen[dependency.key] = true;
          __fsModulePush(graph, dependency);
        }
      }
      for (var j = 0; j < graph.length; j++) graph[j].syncChecked = true;
    }
    var p = __fsModuleEvaluate(m);
    if (__es.promise_state(p) === 2) throw __es.promise_result(p);
    return __fsModuleNamespace(m);
  }
  return __fsModuleSettledResult;
};
