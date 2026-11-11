'use strict';
// Map and Set are runtime builtins over an insertion-ordered hash table in
// Wasm GC arrays (vendor/jawsm/src/wasm.rs, docs/collections.md). This file
// keeps their constructors, the Set methods that take a set-like argument,
// Map.groupBy and @@species; WeakRef and FinalizationRegistry share the
// hidden-state helpers below.
// The whole file is one closure: none of its helpers is a binding of the global
// scope or a property of globalThis, so a page's own globals cannot reach or
// replace them. Map and Set are the only names it assigns on the global object
// (the runtime preinstalls them as non-enumerable data properties).
(function () {
// Shared with iterables.js through the private __es object.
var __fsObject = __es.is_object, __fsEach = __es.each;
var __fsCollectionBind = JAWSM.collectionBind, __fsCollectionState = JAWSM.collectionState;
var __fsCollectionSetArraySlot = (function () {
  var defineProperty = Object.defineProperty;
  var defineArrayDataProperty = __es.define_array_data_property;
  var descriptor = {value:undefined,writable:true,enumerable:true,configurable:true};
  return function (array, index, value) {
    // Collection-owned arrays are fresh intrinsic arrays. The native helper
    // bypasses poisoned inherited numeric setters without allocating a key or
    // converting a descriptor for each entry. Keep the generic path for large
    // JS array indices that cannot cross the Wasm i32 boundary safely.
    if (index <= 2147483647) {
      defineArrayDataProperty(array, index, value);
      return;
    }
    descriptor.value = value;
    defineProperty(array, index, descriptor);
  };
})();
function __fsCollection(self, kind) {
  var state = __fsCollectionState(self);
  if (!state || state.kind !== kind) throw new TypeError('Incompatible collection receiver');
  return state;
}
// The constructors and their methods share one scope. The runtime preinstalls
// the Map and Set global properties as writable and configurable, so these
// `var` bindings keep the spec descriptors and stay on the global-object path.
var __fsCollectionIntrinsics = (function () {
var call0 = __es.call0, call1 = __es.call1, call2 = __es.call2;
var objectCreate = Object.create, defineProperty = Object.defineProperty, trunc = Math.trunc;
var getOwnPropertyDescriptor = Object.getOwnPropertyDescriptor;
var iteratorSymbol = __es.iterator_symbol;
var TypeErrorConstructor = TypeError, RangeErrorConstructor = RangeError;
var ABSENT = {};
// bind(object, isSet) gives a new object its table; step(iterator, absent)
// reads a Set's live SetData through an iterator of its values; copy(target,
// source) copies SetData into an empty Set; group(map, key, value) appends
// to a Map.groupBy group; fill(collection, iterable, method) adds a plain
// Array's elements when the constructor's iteration would be the intrinsic
// one, or returns false.
var bind, step, copy, group, fill, mapSet, setAdd, setHas, setDelete, setValues, setSize;

function Map(iterable = undefined) {
  if (!new.target) throw new TypeErrorConstructor('Map requires new');
  bind(this, false);
  if (iterable !== undefined && iterable !== null) {
    var self = this, add = self.set;
    if (typeof add !== 'function') throw new TypeErrorConstructor('Invalid Map.set');
    var method = iterable[iteratorSymbol];
    if (add === mapSet && fill(self, iterable, method)) return;
    __fsEach(iterable, function (entry) {
      if (!__fsObject(entry)) throw new TypeErrorConstructor('Map entry must be an object');
      call2(add, self, entry[0], entry[1]);
    }, method);
  }
}
function Set(iterable = undefined) {
  if (!new.target) throw new TypeErrorConstructor('Set requires new');
  bind(this, true);
  if (iterable !== undefined && iterable !== null) {
    var self = this, add = self.add;
    if (typeof add !== 'function') throw new TypeErrorConstructor('Invalid Set.add');
    var method = iterable[iteratorSymbol];
    if (add === setAdd && fill(self, iterable, method)) return;
    __fsEach(iterable, function (value) { call1(add, self, value); }, method);
  }
}
var MapPrototype = Map.prototype, SetPrototype = Set.prototype;
var natives = JAWSM.collectionInstall(MapPrototype, SetPrototype);
bind = natives[0]; step = natives[1]; copy = natives[2]; group = natives[3]; fill = natives[4];
mapSet = MapPrototype.set; setAdd = SetPrototype.add; setHas = SetPrototype.has;
setDelete = SetPrototype['delete']; setValues = SetPrototype.values;
setSize = getOwnPropertyDescriptor(SetPrototype, 'size').get;
var isSetIterator = __es.is_set_iterator;
var setIteratorNext = Object.getPrototypeOf(call0(setValues, newSet())).next;

// GetSetRecord: [size, has, keys] of a set-like argument.
function setRecord(other) {
  if (!__fsObject(other)) throw new TypeErrorConstructor('Set method requires a set-like object argument');
  var rawSize = +other.size;
  if (rawSize !== rawSize) throw new TypeErrorConstructor('Set-like size must be a number');
  var size = trunc(rawSize);
  if (size < 0) throw new RangeErrorConstructor('Set-like size must not be negative');
  var has = other.has;
  if (typeof has !== 'function') throw new TypeErrorConstructor('Set-like has must be callable');
  var keys = other.keys;
  if (typeof keys !== 'function') throw new TypeErrorConstructor('Set-like keys must be callable');
  return [size, has, keys];
}
// GetIteratorFromMethod: [iterator, next]. The Set methods propagate errors
// of IteratorStepValue without IteratorClose.
// A Set's own values iterator whose next is the intrinsic one is stepped in
// place (step): its next() would run no code and yield the same values.
function keysIterator(other, keys) {
  var iterator = call0(keys, other);
  if (!__fsObject(iterator)) throw new TypeErrorConstructor('Invalid Set-like keys iterator');
  var next = iterator.next;
  if (typeof next !== 'function') throw new TypeErrorConstructor('Invalid Set-like iterator next');
  return [iterator, next, next === setIteratorNext && isSetIterator(iterator)];
}
// IteratorStepValue: the next value, or ABSENT when done.
function nextKey(keys) {
  if (keys[2]) return step(keys[0], ABSENT);
  var result = call0(keys[1], keys[0]);
  if (!__fsObject(result)) throw new TypeErrorConstructor('Invalid Set-like iterator result');
  return result.done ? ABSENT : result.value;
}
// IteratorClose with a normal completion.
function closeKeys(keys) {
  var iterator = keys[0], close = iterator.return;
  if (close === undefined || close === null) return;
  if (typeof close !== 'function') throw new TypeErrorConstructor('Set-like iterator return must be callable');
  if (!__fsObject(call0(close, iterator))) throw new TypeErrorConstructor('Invalid Set-like iterator return result');
}
function newSet() {
  var result = objectCreate(SetPrototype);
  bind(result, true);
  return result;
}
// The Set methods take a set-like argument; SetData operations call the
// intrinsic methods captured above, never the receiver's properties. Loops
// over the receiver read its live SetData, as the specification's index loops
// do: entries added by callbacks are visited, deleted ones are not.
var setMethods = {
  union(other) {
    call0(setSize, this);
    var record = setRecord(other);
    // GetIteratorFromMethod precedes the SetData copy, so changes that keys
    // makes to this Set are part of the result.
    var keys = keysIterator(other, record[2]);
    var result = copy(newSet(), this), value;
    while ((value = nextKey(keys)) !== ABSENT) call1(setAdd, result, value);
    return result;
  },
  intersection(other) {
    call0(setSize, this);
    var record = setRecord(other), result = newSet(), value;
    if (call0(setSize, this) <= record[0]) {
      var cursor = call0(setValues, this), has = record[1];
      while ((value = step(cursor, ABSENT)) !== ABSENT) {
        if (call1(has, other, value)) call1(setAdd, result, value);
      }
    } else {
      var keys = keysIterator(other, record[2]);
      while ((value = nextKey(keys)) !== ABSENT) {
        if (call1(setHas, this, value)) call1(setAdd, result, value);
      }
    }
    return result;
  },
  difference(other) {
    call0(setSize, this);
    var record = setRecord(other);
    var result = copy(newSet(), this), value;
    if (call0(setSize, this) <= record[0]) {
      var cursor = call0(setValues, result), has = record[1];
      while ((value = step(cursor, ABSENT)) !== ABSENT) {
        if (call1(has, other, value)) call1(setDelete, result, value);
      }
    } else {
      var keys = keysIterator(other, record[2]);
      while ((value = nextKey(keys)) !== ABSENT) call1(setDelete, result, value);
    }
    return result;
  },
  symmetricDifference(other) {
    call0(setSize, this);
    var record = setRecord(other);
    var keys = keysIterator(other, record[2]);
    var result = copy(newSet(), this), value;
    while ((value = nextKey(keys)) !== ABSENT) {
      // SetDataHas reads the live receiver for every value.
      if (call1(setHas, this, value)) call1(setDelete, result, value);
      else call1(setAdd, result, value);
    }
    return result;
  },
  isSubsetOf(other) {
    call0(setSize, this);
    var record = setRecord(other);
    if (call0(setSize, this) > record[0]) return false;
    var cursor = call0(setValues, this), has = record[1], value;
    while ((value = step(cursor, ABSENT)) !== ABSENT) {
      if (!call1(has, other, value)) return false;
    }
    return true;
  },
  isSupersetOf(other) {
    call0(setSize, this);
    var record = setRecord(other);
    if (call0(setSize, this) < record[0]) return false;
    var keys = keysIterator(other, record[2]), value;
    while ((value = nextKey(keys)) !== ABSENT) {
      if (!call1(setHas, this, value)) { closeKeys(keys); return false; }
    }
    return true;
  },
  isDisjointFrom(other) {
    call0(setSize, this);
    var record = setRecord(other), value;
    if (call0(setSize, this) <= record[0]) {
      var cursor = call0(setValues, this), has = record[1];
      while ((value = step(cursor, ABSENT)) !== ABSENT) {
        if (call1(has, other, value)) return false;
      }
    } else {
      var keys = keysIterator(other, record[2]);
      while ((value = nextKey(keys)) !== ABSENT) {
        if (call1(setHas, this, value)) { closeKeys(keys); return false; }
      }
    }
    return true;
  }
};
var setMethodNames = ['union', 'intersection', 'difference', 'symmetricDifference', 'isSubsetOf', 'isSupersetOf', 'isDisjointFrom'];
for (var i = 0; i < setMethodNames.length; i++) {
  defineProperty(SetPrototype, setMethodNames[i], {
    value: JAWSM.ArrayNativeMethod(100 + i, setMethods[setMethodNames[i]]), writable: true, enumerable: false, configurable: true
  });
}

// Each constructor gets its own @@species getter, named "get [Symbol.species]".
function species() {
  return getOwnPropertyDescriptor({get [Symbol.species]() { return this; }}, Symbol.species).get;
}
defineProperty(Map, Symbol.species, {get:species(), configurable:true});
defineProperty(Set, Symbol.species, {get:species(), configurable:true});
defineProperty(Map, 'name', {value:'Map', configurable:true});
defineProperty(Set, 'name', {value:'Set', configurable:true});
defineProperty(Map, 'prototype', {writable:false});
defineProperty(Set, 'prototype', {writable:false});

// IteratorClose for a throw completion: errors from return are ignored.
function closeThrowing(iterator) {
  try {
    var close = iterator.return;
    if (close !== undefined && close !== null) call0(close, iterator);
  } catch (ignored) {}
}
// Map.groupBy groups into a Map that user code cannot reach until it is
// returned, through the runtime's MapData operations, so later changes to
// Map.prototype.set do not affect the algorithm.
defineProperty(Map, 'groupBy', {
  value: ({ groupBy(items, callback) {
    if (items === null || items === undefined) throw new TypeErrorConstructor('Map.groupBy items must not be null or undefined');
    if (typeof callback !== 'function') throw new TypeErrorConstructor('Map.groupBy callback must be callable');
    var method = items[iteratorSymbol];
    if (typeof method !== 'function') throw new TypeErrorConstructor('Map.groupBy items must be iterable');
    var iterator = call0(method, items);
    if (!__fsObject(iterator)) throw new TypeErrorConstructor('Map.groupBy iterator must be an object');
    var next = iterator.next;
    if (typeof next !== 'function') throw new TypeErrorConstructor('Map.groupBy iterator next must be callable');
    var map = objectCreate(MapPrototype), index = 0;
    bind(map, false);
    while (true) {
      if (index >= 9007199254740991) {
        var error = new TypeErrorConstructor('Map.groupBy index exceeds the safe integer limit');
        closeThrowing(iterator);
        throw error;
      }
      var result = call0(next, iterator);
      if (!__fsObject(result)) throw new TypeErrorConstructor('Map.groupBy iterator result must be an object');
      if (result.done) return map;
      var value = result.value, key;
      try { key = call2(callback, undefined, value, index); }
      catch (thrown) { closeThrowing(iterator); throw thrown; }
      group(map, key, value);
      index++;
    }
  }}).groupBy,
  writable: true, enumerable: false, configurable: true
});

return {Map:Map,Set:Set};
})();
Map = __fsCollectionIntrinsics.Map; Set = __fsCollectionIntrinsics.Set;

// WeakMap and WeakSet keep no reference to their keys or values: a collection is
// only an identity, and each entry lives in a hidden table on its key (the
// runtime's fs_weak_table_for), so an entry is collectable once its key is, and
// a collection that dies first has its entries dropped from the tables later
// (docs/weak-references.md). The methods are runtime builtins.
// FinalizationRegistry runs cleanup callbacks for targets the collector found
// dead. WeakRef still keeps its target alive: Wasm GC has no weak references, a
// sentinel only reports a death, and the specification lets deref always return
// the target. Kinds 5 and 6 stay clear of iterator record kinds 0-2 and the
// runtime's weak collection kinds 3 and 4.
// Shared helpers keep each check to one call, which keeps the prelude small.
(function () {
  var TypeErrorConstructor = TypeError, defineProperty = Object.defineProperty;
  var canBeHeldWeakly = JAWSM.canBeHeldWeakly, call1 = __es.call1, call2 = __es.call2;
  // Cleanup jobs share the native microtask queue; the drain calls the poll
  // below whenever the queue is empty, once a registry has registrations.
  var queueJob = __es.queue_job, setFinalizationPoll = __es.finalization_poll, finalizing = false;
  var WEAK_REF = 5, REGISTRY = 6;
  var INVALID = 'Invalid weak collection value', REQUIRES_NEW = 'Constructor requires new';
  var weakMapSet = JAWSM.weakMapSet, weakMapLookup = JAWSM.weakMapLookup, ABSENT = {};

  function invalid(message) { throw new TypeErrorConstructor(message); }
  function install(constructor, name, length, methods) {
    // Function declarations here get an empty name, so set the standard one.
    defineProperty(constructor, 'name', {value:name, configurable:true});
    defineProperty(constructor, 'length', {value:length, configurable:true});
    defineProperty(constructor, 'prototype', {writable:false});
    var names = Object.keys(methods);
    for (var i = 0; i < names.length; i++) {
      defineProperty(constructor.prototype, names[i], {value:methods[names[i]], writable:true, enumerable:false, configurable:true});
    }
    defineProperty(constructor.prototype, Symbol.toStringTag, {value:name, configurable:true});
    defineProperty(globalThis, name, {value:constructor, writable:true, enumerable:false, configurable:true});
  }

  // WeakMap(iterable) and WeakSet(iterable) share one body; create binds the
  // new object's collection identity and isMap selects the entry shape.
  function weakConstructor(create, adder, isMap) {
    return function (iterable) {
      if (!new.target) invalid(REQUIRES_NEW);
      create(this);
      if (iterable !== undefined && iterable !== null) {
        var self = this, add = self[adder];
        if (typeof add !== 'function') invalid(INVALID);
        __fsEach(iterable, function (item) {
          if (!isMap) { call1(add, self, item); return; }
          if (!__fsObject(item)) invalid(INVALID);
          call2(add, self, item[0], item[1]);
        });
      }
    };
  }

  install(weakConstructor(JAWSM.weakMapNew, 'set', true), 'WeakMap', 0, {
    delete: JAWSM.weakMapDelete,
    get: JAWSM.weakMapGet,
    getOrInsert: JAWSM.weakMapGetOrInsert,
    // The lookup checks the receiver and key; the callback runs only for a
    // missing key and may insert or replace it, so Set then overwrites.
    getOrInsertComputed(key, callbackfn) {
      var found = weakMapLookup(this, key, ABSENT);
      if (typeof callbackfn !== 'function') invalid(INVALID);
      if (found !== ABSENT) return found;
      var value = call1(callbackfn, undefined, key);
      call2(weakMapSet, this, key, value);
      return value;
    },
    has: JAWSM.weakMapHas,
    set: weakMapSet
  });

  install(weakConstructor(JAWSM.weakSetNew, 'add', false), 'WeakSet', 0, {
    add: JAWSM.weakSetAdd,
    delete: JAWSM.weakSetDelete,
    has: JAWSM.weakSetHas
  });

  function WeakRef(target) {
    if (!new.target) invalid(REQUIRES_NEW);
    if (!canBeHeldWeakly(target)) invalid(INVALID);
    __fsCollectionBind(this, {kind:WEAK_REF, target:target});
  }
  install(WeakRef, 'WeakRef', 1, {
    deref() {
      var record = __fsCollectionState(this);
      if (!record || record.kind !== WEAK_REF) invalid(INVALID);
      return record.target;
    }
  });

  // FinalizationRegistry. A registration is a cell {id, state, held, live}. The
  // target's hidden table keeps an (id, sentinel) pair per registration, and
  // only the target reaches those sentinels, so when the collector finds the
  // target dead the host reports the id (JAWSM.weakPopCell). The next time the
  // job queue drains, the cell moves to its registry's pending list and one
  // cleanup job per registry calls cleanupCallback(heldValue) for each, in
  // registration order (the host orders reports by registration count). An id is
  // generation * 2^32 + slot, so cells live in a plain array of reusable slots
  // until they are unregistered or their target dies, and the id of a cell that
  // was unregistered never names the cell that reuses its slot. The table keeps
  // the registry's state, callback and held values alive, so a registry the
  // program dropped still runs callbacks, which the specification permits.
  // Unregister tokens are weak: tokens maps each to its cells, stored on the
  // token itself. The job queue polls only after the first registration.
  var cellSlots = [], cellGenerations = [], cellFree = [], cellFreeCount = 0;
  var SLOT_LIMIT = 4294967296, GENERATION_LIMIT = 2097152, registered = 0;
  var tokens = JAWSM.weakMapNew(Object.create(null));
  var weakMapGet = JAWSM.weakMapGet, weakMapDelete = JAWSM.weakMapDelete;
  var registrationsOf = JAWSM.weakRegistrations, cellSentinel = JAWSM.weakCellSentinel, popCell = JAWSM.weakPopCell;
  var setSlot = __fsCollectionSetArraySlot;

  function cellFor(id) {
    var slot = id % SLOT_LIMIT;
    return cellGenerations[slot] === (id - slot) / SLOT_LIMIT ? cellSlots[slot] : undefined;
  }
  function addCell(cell) {
    var slot;
    if (cellFreeCount !== 0) slot = cellFree[--cellFreeCount];
    else { slot = cellSlots.length; setSlot(cellSlots, slot, undefined); setSlot(cellGenerations, slot, 0); }
    cell.id = cellGenerations[slot] * SLOT_LIMIT + slot;
    cellSlots[slot] = cell;
    return cell.id;
  }
  // A slot whose generations are used up is retired, never reused.
  function removeCell(cell) {
    var slot = cell.id % SLOT_LIMIT, generation = cellGenerations[slot];
    if (cellSlots[slot] !== cell) return;
    cellSlots[slot] = undefined;
    if (++generation < GENERATION_LIMIT) { cellGenerations[slot] = generation; setSlot(cellFree, cellFreeCount++, slot); }
    else cellGenerations[slot] = -1;
  }
  // Lists grow by doubling; pruning at powers of two keeps their cost amortized.
  function pruneRegistrations(list) {
    var kept = 0;
    for (var i = 0; i < list.length; i += 2) {
      if (cellFor(list[i]) !== undefined) {
        if (kept !== i) { setSlot(list, kept, list[i]); setSlot(list, kept + 1, list[i + 1]); }
        kept += 2;
      }
    }
    list.length = kept;
  }
  function pruneCells(list) {
    var kept = 0;
    for (var i = 0; i < list.length; i++) if (list[i].live) { if (kept !== i) setSlot(list, kept, list[i]); kept++; }
    list.length = kept;
  }
  function cleanup(state) {
    state.queued = false;
    var pending = state.pending;
    state.pending = [];
    for (var i = 0; i < pending.length; i++) {
      var cell = pending[i];
      if (!cell.live) continue;
      cell.live = false;
      var held = cell.held;
      cell.held = undefined;
      try { call1(state.callback, undefined, held); }
      catch (error) {
        // The remaining cells get another job; this one reports the error.
        var rest = [];
        for (var j = i + 1; j < pending.length; j++) setSlot(rest, rest.length, pending[j]);
        for (var k = 0; k < state.pending.length; k++) setSlot(rest, rest.length, state.pending[k]);
        state.pending = rest;
        if (rest.length !== 0 && !state.queued) { state.queued = true; queueJob(cleanup, state, 0); }
        throw error;
      }
    }
  }
  // Called when the job queue is empty: true if it queued cleanup jobs.
  var finalizationPoll = function () {
    var queued = false, id;
    while ((id = popCell()) >= 0) {
      var cell = cellFor(id);
      if (cell === undefined) continue;
      removeCell(cell);
      var state = cell.state;
      setSlot(state.pending, state.pending.length, cell);
      if (!state.queued) { state.queued = true; queueJob(cleanup, state, 0); queued = true; }
    }
    return queued;
  };

  function FinalizationRegistry(cleanupCallback) {
    if (!new.target) invalid(REQUIRES_NEW);
    if (typeof cleanupCallback !== 'function') invalid(INVALID);
    __fsCollectionBind(this, {kind:REGISTRY, callback:cleanupCallback, pending:[], queued:false});
  }
  install(FinalizationRegistry, 'FinalizationRegistry', 1, {
    register(target, heldValue, unregisterToken) {
      var state = __fsCollection(this, REGISTRY);
      if (!canBeHeldWeakly(target) || target === heldValue) invalid(INVALID);
      var hasToken = unregisterToken !== undefined;
      if (hasToken && !canBeHeldWeakly(unregisterToken)) invalid(INVALID);
      var cell = {id:0, state:state, held:heldValue, live:true};
      var id = addCell(cell);
      var list = registrationsOf(target), length = list.length;
      if (length >= 32 && (length & (length - 1)) === 0) { pruneRegistrations(list); length = list.length; }
      setSlot(list, length, id);
      setSlot(list, length + 1, cellSentinel(id, ++registered));
      if (hasToken) {
        var owned = call1(weakMapGet, tokens, unregisterToken);
        if (owned === undefined) { owned = []; call2(weakMapSet, tokens, unregisterToken, owned); }
        else if (owned.length >= 8 && (owned.length & (owned.length - 1)) === 0) pruneCells(owned);
        setSlot(owned, owned.length, cell);
      }
      if (!finalizing) { finalizing = true; setFinalizationPoll(finalizationPoll); }
      // A long job cannot drain the queue, so move dead cells out of the
      // table now and then; their cleanup still waits for a drain.
      if ((registered & 1023) === 0) finalizationPoll();
    },
    unregister(unregisterToken) {
      var state = __fsCollection(this, REGISTRY);
      if (!canBeHeldWeakly(unregisterToken)) invalid(INVALID);
      var owned = call1(weakMapGet, tokens, unregisterToken);
      if (owned === undefined) return false;
      var removed = false, kept = 0;
      for (var i = 0; i < owned.length; i++) {
        var cell = owned[i];
        if (!cell.live) continue;
        if (cell.state === state) {
          cell.live = false;
          cell.held = undefined;
          removeCell(cell);
          removed = true;
        } else setSlot(owned, kept++, cell);
      }
      owned.length = kept;
      if (kept === 0) call1(weakMapDelete, tokens, unregisterToken);
      return removed;
    }
  });
  // register declares its optional token as a third parameter; the spec length is 2.
  defineProperty(FinalizationRegistry.prototype.register, 'length', {value:2, configurable:true});
})();
})();
