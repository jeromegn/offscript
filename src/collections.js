'use strict';
// Hash buckets give expected constant-time lookup. Ordered slots have monotonic
// sequence numbers; iterators survive compaction without retaining deleted keys.
// The whole file is one closure: none of its helpers is a binding of the global
// scope or a property of globalThis, so a page's own globals cannot reach or
// replace them. Map and Set are the only names it assigns on the global object
// (the runtime preinstalls them as non-enumerable data properties).
(function () {
// Shared with iterables.js through the private __es object.
var __fsObject = __es.is_object, __fsEach = __es.each, __fsIteratorPrototype = __es.iterator_prototype;
var __fsCollectionHash = JAWSM.collectionHash, __fsCollectionEqual = JAWSM.collectionEqual;
var __fsCollectionBind = JAWSM.collectionBind, __fsCollectionState = JAWSM.collectionState;
var __fsCollectionObjectCreate = Object.create, __fsCollectionTrunc = Math.trunc;
var __fsCollectionDefineProperty = Object.defineProperty;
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
var __fsCollectionFreshBuckets = (function () {
  var ArrayConstructor = Array, setPrototypeOf = Object.setPrototypeOf;
  return function (capacity) {
    // A real Array keeps the engine's indexed lookup path. Its null prototype
    // prevents any inherited numeric getter or setter from observing slots.
    return setPrototypeOf(new ArrayConstructor(capacity), null);
  };
})();
function __fsCollection(self, kind) {
  var state = __fsCollectionState(self);
  if (!state || state.kind !== kind) throw new TypeError('Incompatible collection receiver');
  return state;
}
function __fsCollectionFreshState(kind) {
  return {kind:kind, buckets:__fsCollectionFreshBuckets(16), mask:15, entries:[], size:0, sequence:0};
}
function __fsCollectionNew(self, kind) {
  return __fsCollectionBind(self, __fsCollectionFreshState(kind));
}
function __fsCollectionFind(state, key, hash) {
  var node = state.buckets[hash & state.mask];
  while (node) { if (node.hash === hash && __fsCollectionEqual(node.key, key)) return node; node = node.next; }
  return undefined;
}
function __fsCollectionRehash(state, capacity) {
  var buckets = __fsCollectionFreshBuckets(capacity), entries = [], mask = capacity - 1;
  for (var i = 0; i < state.entries.length; i++) {
    var node = state.entries[i];
    if (node.alive) {
      var slot = node.hash & mask;
      node.next = buckets[slot];
      buckets[slot] = node;
      __fsCollectionSetArraySlot(entries, entries.length, node);
    }
  }
  state.entries = entries; state.buckets = buckets; state.mask = mask;
}
function __fsCollectionPut(state, key, value) {
  if (key === 0) key = 0; // Canonicalize negative zero without coercing keys.
  var hash = __fsCollectionHash(key), node = __fsCollectionFind(state,key,hash);
  if (node) { node.value = value; return; }
  if ((state.size + 1) * 4 > (state.mask + 1) * 3) __fsCollectionRehash(state,(state.mask + 1) * 2);
  if (state.sequence >= 9007199254740991) throw new RangeError('Collection insertion sequence exhausted');
  var slot = hash & state.mask;
  node = {key:key,value:value,hash:hash,sequence:++state.sequence,alive:true,next:state.buckets[slot]};
  state.buckets[slot] = node;
  __fsCollectionSetArraySlot(state.entries, state.entries.length, node);
  state.size++;
}
function __fsCollectionDelete(state, key) {
  var hash = __fsCollectionHash(key), slot = hash & state.mask, node = state.buckets[slot], previous;
  while (node) {
    if (node.hash === hash && __fsCollectionEqual(node.key,key)) {
      if (previous) previous.next = node.next; else state.buckets[slot] = node.next;
      node.alive = false; node.key = undefined; node.value = undefined; node.next = undefined; state.size--;
      if (state.entries.length > state.size * 2 + 32) {
        var capacity = state.mask + 1; while (capacity > 16 && state.size * 4 < capacity) capacity /= 2;
        __fsCollectionRehash(state,capacity);
      }
      return true;
    }
    previous = node; node = node.next;
  }
  return false;
}
function __fsCollectionClear(state) { state.entries = []; state.buckets = __fsCollectionFreshBuckets(16); state.mask = 15; state.size = 0; }
function __fsCollectionNext(state, sequence) {
  var lo = 0, hi = state.entries.length;
  while (lo < hi) { var mid = (lo + hi) >>> 1; if (state.entries[mid].sequence <= sequence) lo = mid + 1; else hi = mid; }
  while (lo < state.entries.length) { var node = state.entries[lo++]; if (node.alive) return node; }
  return undefined;
}
function __fsCollectionIteratorNext(receiver, expectedKind) {
  var record = __fsCollectionState(receiver);
  if (!record || record.collectionKind !== expectedKind) {
    throw new TypeError('Incompatible collection iterator receiver');
  }
  if (record.done) return {value:undefined,done:true};
  var node = __fsCollectionNext(record.state,record.sequence);
  if (!node) {
    record.done = true;
    // Drop the collection reference on completion so an exhausted iterator
    // does not keep a large, otherwise unreachable collection alive.
    record.state = undefined;
    return {value:undefined,done:true};
  }
  record.sequence = node.sequence;
  return {value:record.kind === 0 ? node.key : record.kind === 1 ? node.value : [node.key,node.value],done:false};
}
var __fsMapCollectionIteratorNext = ({next() { return __fsCollectionIteratorNext(this,0); }}).next;
var __fsSetCollectionIteratorNext = ({next() { return __fsCollectionIteratorNext(this,1); }}).next;
var __fsCollectionIteratorPrototype = __fsIteratorPrototype;
var __fsMapCollectionIteratorPrototype = __fsCollectionObjectCreate(__fsCollectionIteratorPrototype);
var __fsSetCollectionIteratorPrototype = __fsCollectionObjectCreate(__fsCollectionIteratorPrototype);
__fsCollectionDefineProperty(__fsMapCollectionIteratorPrototype,'next',{
  value:__fsMapCollectionIteratorNext,writable:true,configurable:true
});
__fsCollectionDefineProperty(__fsSetCollectionIteratorPrototype,'next',{
  value:__fsSetCollectionIteratorNext,writable:true,configurable:true
});
__fsCollectionDefineProperty(__fsMapCollectionIteratorPrototype,Symbol.toStringTag,{
  value:'Map Iterator',configurable:true
});
__fsCollectionDefineProperty(__fsSetCollectionIteratorPrototype,Symbol.toStringTag,{
  value:'Set Iterator',configurable:true
});
function __fsCollectionIterator(state, kind) {
  var iterator = {__proto__:state.kind === 0 ? __fsMapCollectionIteratorPrototype : __fsSetCollectionIteratorPrototype};
  __fsCollectionBind(iterator,{state:state,kind:kind,collectionKind:state.kind,sequence:0,done:false});
  return iterator;
}
// Set-like keys methods return an iterator directly. GetIteratorFromMethod
// reads `next` once, does not perform a second @@iterator lookup, and the
// caller propagates IteratorStepValue errors without IteratorClose.
function __fsCollectionEachIterator(iterator, callback) {
  if (!__fsObject(iterator)) throw new TypeError('Invalid Set-like keys iterator');
  var next = iterator.next;
  if (typeof next !== 'function') throw new TypeError('Invalid Set-like iterator next');
  while (true) {
    var step = __es.call0(next,iterator);
    if (!__fsObject(step)) throw new TypeError('Invalid Set-like iterator result');
    if (step.done) return;
    callback(step.value);
  }
}
// The constructors and their methods share one scope. The runtime preinstalls
// the Map and Set global properties as writable and configurable, so these
// `var` bindings keep the spec descriptors and stay on the global-object path.
var __fsCollectionIntrinsics = (function () {
function Map(iterable = undefined) {
  if (!new.target) throw new TypeError('Map requires new');
  __fsCollectionNew(this,0);
  if (iterable !== undefined && iterable !== null) {
    var self = this, add = self.set; if (typeof add !== 'function') throw new TypeError('Invalid Map.set');
    __fsEach(iterable,function(entry){if(!__fsObject(entry))throw new TypeError('Map entry must be an object');add.call(self,entry[0],entry[1]);});
  }
}
// Methods use method definitions, so they have no [[Construct]] and take their
// names from the property keys. A default parameter gives forEach length 1.
Map.prototype.set = ({set(key,value) { __fsCollectionPut(__fsCollection(this,0),key,value); return this; }}).set;
Map.prototype.get = ({get(key) { var state=__fsCollection(this,0),node=__fsCollectionFind(state,key,__fsCollectionHash(key));return node?node.value:undefined; }}).get;
Map.prototype.has = ({has(key) { var state=__fsCollection(this,0);return __fsCollectionFind(state,key,__fsCollectionHash(key))!==undefined; }}).has;
Map.prototype.delete = ({delete(key) { return __fsCollectionDelete(__fsCollection(this,0),key); }}).delete;
Map.prototype.clear = ({clear() { __fsCollectionClear(__fsCollection(this,0)); }}).clear;
Map.prototype.keys = ({keys() { return __fsCollectionIterator(__fsCollection(this,0),0); }}).keys;
Map.prototype.values = ({values() { return __fsCollectionIterator(__fsCollection(this,0),1); }}).values;
Map.prototype.entries = ({entries() { return __fsCollectionIterator(__fsCollection(this,0),2); }}).entries;
Map.prototype[Symbol.iterator] = Map.prototype.entries;
Map.prototype.forEach = ({forEach(callback,thisArg = undefined) {
  var state=__fsCollection(this,0);if(typeof callback!=='function')throw new TypeError('Callback required');
  var sequence=0,node;
  while((node=__fsCollectionNext(state,sequence))!==undefined){sequence=node.sequence;callback.call(thisArg,node.value,node.key,this);}
}}).forEach;
// Upsert methods. GetOrInsert and GetOrInsertComputed look up the canonical key
// first. An insertion made by the callback is overwritten, as the spec requires.
Map.prototype.getOrInsert = ({getOrInsert(key,value) {
  var state=__fsCollection(this,0); if (key === 0) key = 0;
  var node=__fsCollectionFind(state,key,__fsCollectionHash(key));
  if (node) return node.value;
  __fsCollectionPut(state,key,value);
  return value;
}}).getOrInsert;
Map.prototype.getOrInsertComputed = ({getOrInsertComputed(key,callbackfn) {
  var state=__fsCollection(this,0);
  if (typeof callbackfn!=='function') throw new TypeError('Callback required');
  if (key === 0) key = 0;
  var node=__fsCollectionFind(state,key,__fsCollectionHash(key));
  if (node) return node.value;
  var value=__es.call1(callbackfn,undefined,key);
  __fsCollectionPut(state,key,value);
  return value;
}}).getOrInsertComputed;
Object.defineProperty(Map.prototype,'size',{configurable:true,get:Object.getOwnPropertyDescriptor({get size() { return __fsCollection(this,0).size; }},'size').get});
Object.defineProperty(Map.prototype,Symbol.toStringTag,{value:'Map',configurable:true});
function Set(iterable = undefined) {
  if (!new.target) throw new TypeError('Set requires new');
  __fsCollectionNew(this,1);
  if (iterable !== undefined && iterable !== null) { var self=this,add=self.add;if(typeof add!=='function')throw new TypeError('Invalid Set.add');__fsEach(iterable,function(value){add.call(self,value);}); }
}
Set.prototype.add = ({add(value) {if(value===0)value=0;__fsCollectionPut(__fsCollection(this,1),value,value);return this;}}).add;
Set.prototype.has = ({has(key) {var state=__fsCollection(this,1);return __fsCollectionFind(state,key,__fsCollectionHash(key))!==undefined;}}).has;
Set.prototype.delete = ({delete(key) {return __fsCollectionDelete(__fsCollection(this,1),key);}}).delete;
Set.prototype.clear = ({clear() {__fsCollectionClear(__fsCollection(this,1));}}).clear;
Set.prototype.values = ({values() {return __fsCollectionIterator(__fsCollection(this,1),1);}}).values;
Set.prototype.keys = Set.prototype.values;
Set.prototype.entries = ({entries() {return __fsCollectionIterator(__fsCollection(this,1),2);}}).entries;
Set.prototype[Symbol.iterator] = Set.prototype.values;
Set.prototype.forEach = ({forEach(callback,thisArg = undefined) {
  var state=__fsCollection(this,1);if(typeof callback!=='function')throw new TypeError('Callback required');
  var sequence=0,node;while((node=__fsCollectionNext(state,sequence))!==undefined){sequence=node.sequence;callback.call(thisArg,node.key,node.key,this);}
}}).forEach;
var __fsSetPrototype = Set.prototype;
Set.prototype.union = ({union(other) {
  var thisState = __fsCollection(this,1);
  if (!__fsObject(other)) throw new TypeError('Set.prototype.union requires an object argument');
  var rawSize = +other.size;
  if (rawSize !== rawSize) throw new TypeError('Set-like size must be a number');
  var otherSize = __fsCollectionTrunc(rawSize);
  if (otherSize < 0) throw new RangeError('Set-like size must not be negative');
  var otherHas = other.has;
  if (typeof otherHas !== 'function') throw new TypeError('Set-like has must be callable');
  var otherKeys = other.keys;
  if (typeof otherKeys !== 'function') throw new TypeError('Set-like keys must be callable');

  // GetIteratorFromMethod precedes the receiver snapshot. The keys method may
  // mutate this Set, and that mutation is therefore part of the copied SetData.
  var iterator = __es.call0(otherKeys,other);
  if (!__fsObject(iterator)) throw new TypeError('Invalid Set-like keys iterator');
  var next = iterator.next;
  if (typeof next !== 'function') throw new TypeError('Invalid Set-like iterator next');

  var resultState = __fsCollectionFreshState(1);
  var sourceEntries = thisState.entries, sourceLength = sourceEntries.length;
  for (var i=0;i<sourceLength;i++) {
    var node = sourceEntries[i];
    if (node.alive) __fsCollectionPut(resultState,node.key,node.key);
  }

  // IteratorStepValue abrupt completions propagate directly for Set-like
  // operations; union never exits early, so IteratorClose is not applicable.
  while (true) {
    var step = __es.call0(next,iterator);
    if (!__fsObject(step)) throw new TypeError('Invalid Set-like iterator result');
    if (step.done) {
      var result = __fsCollectionObjectCreate(__fsSetPrototype);
      __fsCollectionBind(result,resultState);
      return result;
    }
    var value = step.value;
    if (value === 0) value = 0;
    // Put preserves an existing key's position, and the canonicalized value
    // is unchanged for duplicates. Avoid hashing and traversing the bucket twice.
    __fsCollectionPut(resultState,value,value);
  }
}}).union;

Set.prototype.difference = ({difference(other) {
  var thisState = __fsCollection(this,1);
  if (!__fsObject(other)) throw new TypeError('Set.prototype.difference requires an object argument');
  var rawSize = +other.size;
  if (rawSize !== rawSize) throw new TypeError('Set-like size must be a number');
  var otherSize = __fsCollectionTrunc(rawSize);
  if (otherSize < 0) throw new RangeError('Set-like size must not be negative');
  var otherHas = other.has;
  if (typeof otherHas !== 'function') throw new TypeError('Set-like has must be callable');
  var otherKeys = other.keys;
  if (typeof otherKeys !== 'function') throw new TypeError('Set-like keys must be callable');

  // Copy SetData before a call to user-provided has or keys code. This keeps
  // the result and the small-side traversal independent of receiver mutation.
  var result = __fsCollectionObjectCreate(__fsSetPrototype);
  __fsCollectionNew(result,1);
  var resultState = __fsCollectionState(result);
  var i, node;
  var sourceEntries = thisState.entries, sourceLength = sourceEntries.length;
  for (i=0;i<sourceLength;i++) {
    node = sourceEntries[i];
    if (node.alive) __fsCollectionPut(resultState,node.key,node.key);
  }

  if (thisState.size <= otherSize) {
    sourceEntries = resultState.entries;
    sourceLength = sourceEntries.length;
    for (i=0;i<sourceLength;i++) {
      node = sourceEntries[i];
      if (!node.alive) continue;
      if (__es.call1(otherHas,other,node.key)) __fsCollectionDelete(resultState,node.key);
    }
  } else {
    var otherIterator = __es.call0(otherKeys,other);
    __fsCollectionEachIterator(otherIterator,function(value) { __fsCollectionDelete(resultState,value); });
  }
  return result;
}}).difference;
Object.defineProperty(Set.prototype,'size',{configurable:true,get:Object.getOwnPropertyDescriptor({get size() { return __fsCollection(this,1).size; }},'size').get});
Object.defineProperty(Set.prototype,Symbol.toStringTag,{value:'Set',configurable:true});

Set.prototype.intersection = ({intersection(other) {
  var thisState = __fsCollection(this,1);
  if (!__fsObject(other)) throw new TypeError('Set.prototype.intersection requires an object argument');
  var rawSize = +other.size;
  if (rawSize !== rawSize) throw new TypeError('Set-like size must be a number');
  var otherSize = __fsCollectionTrunc(rawSize);
  if (otherSize < 0) throw new RangeError('Set-like size must not be negative');
  var otherHas = other.has;
  if (typeof otherHas !== 'function') throw new TypeError('Set-like has must be callable');
  var otherKeys = other.keys;
  if (typeof otherKeys !== 'function') throw new TypeError('Set-like keys must be callable');

  var result = __fsCollectionObjectCreate(__fsSetPrototype);
  __fsCollectionNew(result,1);
  var resultState = __fsCollectionState(result);
  if (thisState.size <= otherSize) {
    // Traverse SetData by sequence so mutations from has callbacks are visible
    // without retaining an array that may become stale after compaction.
    var sequence = 0, node;
    while ((node = __fsCollectionNext(thisState,sequence)) !== undefined) {
      sequence = node.sequence;
      var value = node.key;
      if (__es.call1(otherHas,other,value)) __fsCollectionPut(resultState,value,value);
    }
  } else {
    var otherIterator = __es.call0(otherKeys,other);
    __fsCollectionEachIterator(otherIterator,function(value) {
      // SetData stores +0 for every zero key. A Set-like keys iterator may
      // still yield -0, so canonicalize the value as well as the hash key.
      if (value === 0) value = 0;
      var hash = __fsCollectionHash(value);
      if (__fsCollectionFind(thisState,value,hash) !== undefined &&
          __fsCollectionFind(resultState,value,hash) === undefined) {
        __fsCollectionPut(resultState,value,value);
      }
    });
  }
  return result;
}}).intersection;

Set.prototype.symmetricDifference = ({symmetricDifference(other) {
  var thisState = __fsCollection(this,1);
  if (!__fsObject(other)) throw new TypeError('Set.prototype.symmetricDifference requires an object argument');
  var rawSize = +other.size;
  if (rawSize !== rawSize) throw new TypeError('Set-like size must be a number');
  var otherSize = __fsCollectionTrunc(rawSize);
  if (otherSize < 0) throw new RangeError('Set-like size must not be negative');
  var otherHas = other.has;
  if (typeof otherHas !== 'function') throw new TypeError('Set-like has must be callable');
  var otherKeys = other.keys;
  if (typeof otherKeys !== 'function') throw new TypeError('Set-like keys must be callable');

  // GetIteratorFromMethod runs before the SetData copy. keys() and the
  // iterator's next getter may mutate the receiver, so snapshot after both.
  var iterator = __es.call0(otherKeys,other);
  if (!__fsObject(iterator)) throw new TypeError('Invalid Set-like keys iterator');
  var next = iterator.next;
  if (typeof next !== 'function') throw new TypeError('Invalid Set-like iterator next');

  var resultState = __fsCollectionFreshState(1);
  var sourceEntries = thisState.entries, sourceLength = sourceEntries.length;
  for (var i=0;i<sourceLength;i++) {
    var node = sourceEntries[i];
    if (node.alive) __fsCollectionPut(resultState,node.key,node.key);
  }

  // SetDataHas queries the live receiver on every key, while membership in
  // resultState reflects the snapshot plus earlier iterator values.
  while (true) {
    var step = __es.call0(next,iterator);
    if (!__fsObject(step)) throw new TypeError('Invalid Set-like iterator result');
    if (step.done) {
      var result = __fsCollectionObjectCreate(__fsSetPrototype);
      __fsCollectionBind(result,resultState);
      return result;
    }
    var value = step.value;
    if (value === 0) value = 0;
    var hash = __fsCollectionHash(value);
    // Delete and Put already perform their own membership check. Both are
    // no-ops for a missing deletion or a duplicate insertion, respectively.
    if (__fsCollectionFind(thisState,value,hash) !== undefined) {
      __fsCollectionDelete(resultState,value);
    } else {
      __fsCollectionPut(resultState,value,value);
    }
  }
}}).symmetricDifference;

Set.prototype.isSubsetOf = ({isSubsetOf(other) {
  var thisState = __fsCollection(this,1);
  if (!__fsObject(other)) throw new TypeError('Set.prototype.isSubsetOf requires an object argument');
  var rawSize = +other.size;
  if (rawSize !== rawSize) throw new TypeError('Set-like size must be a number');
  var otherSize = __fsCollectionTrunc(rawSize);
  if (otherSize < 0) throw new RangeError('Set-like size must not be negative');
  var otherHas = other.has;
  if (typeof otherHas !== 'function') throw new TypeError('Set-like has must be callable');
  var otherKeys = other.keys;
  if (typeof otherKeys !== 'function') throw new TypeError('Set-like keys must be callable');
  if (thisState.size > otherSize) return false;
  var sequence = 0, node;
  while ((node = __fsCollectionNext(thisState,sequence)) !== undefined) {
    sequence = node.sequence;
    if (!__es.call1(otherHas,other,node.key)) return false;
  }
  return true;
}}).isSubsetOf;

Set.prototype.isSupersetOf = ({isSupersetOf(other) {
  var thisState = __fsCollection(this,1);
  if (!__fsObject(other)) throw new TypeError('Set.prototype.isSupersetOf requires an object argument');
  var rawSize = +other.size;
  if (rawSize !== rawSize) throw new TypeError('Set-like size must be a number');
  var otherSize = __fsCollectionTrunc(rawSize);
  if (otherSize < 0) throw new RangeError('Set-like size must not be negative');
  var otherHas = other.has;
  if (typeof otherHas !== 'function') throw new TypeError('Set-like has must be callable');
  var otherKeys = other.keys;
  if (typeof otherKeys !== 'function') throw new TypeError('Set-like keys must be callable');
  if (thisState.size < otherSize) return false;

  var iterator = __es.call0(otherKeys,other);
  if (!__fsObject(iterator)) throw new TypeError('Invalid Set-like keys iterator');
  var next = iterator.next;
  if (typeof next !== 'function') throw new TypeError('Invalid Set-like iterator next');
  while (true) {
    var step = __es.call0(next,iterator);
    if (!__fsObject(step)) throw new TypeError('Invalid Set-like iterator result');
    if (step.done) return true;
    var value = step.value;
    if (__fsCollectionFind(thisState,value,__fsCollectionHash(value)) === undefined) {
      var close = iterator.return;
      if (close !== undefined && close !== null) {
        if (typeof close !== 'function') throw new TypeError('Set-like iterator return must be callable');
        var closeResult = __es.call0(close,iterator);
        if (!__fsObject(closeResult)) throw new TypeError('Invalid Set-like iterator return result');
      }
      return false;
    }
  }
}}).isSupersetOf;

Set.prototype.isDisjointFrom = ({isDisjointFrom(other) {
  var thisState = __fsCollection(this,1);
  if (!__fsObject(other)) throw new TypeError('Set.prototype.isDisjointFrom requires an object argument');
  var rawSize = +other.size;
  if (rawSize !== rawSize) throw new TypeError('Set-like size must be a number');
  var otherSize = __fsCollectionTrunc(rawSize);
  if (otherSize < 0) throw new RangeError('Set-like size must not be negative');
  var otherHas = other.has;
  if (typeof otherHas !== 'function') throw new TypeError('Set-like has must be callable');
  var otherKeys = other.keys;
  if (typeof otherKeys !== 'function') throw new TypeError('Set-like keys must be callable');

  if (thisState.size <= otherSize) {
    var sequence = 0, node;
    while ((node = __fsCollectionNext(thisState,sequence)) !== undefined) {
      sequence = node.sequence;
      if (__es.call1(otherHas,other,node.key)) return false;
    }
  } else {
    var iterator = __es.call0(otherKeys,other);
    if (!__fsObject(iterator)) throw new TypeError('Invalid Set-like keys iterator');
    var next = iterator.next;
    if (typeof next !== 'function') throw new TypeError('Invalid Set-like iterator next');
    while (true) {
      var step = __es.call0(next,iterator);
      if (!__fsObject(step)) throw new TypeError('Invalid Set-like iterator result');
      if (step.done) return true;
      var value = step.value;
      if (__fsCollectionFind(thisState,value,__fsCollectionHash(value)) !== undefined) {
        var close = iterator.return;
        if (close !== undefined && close !== null) {
          if (typeof close !== 'function') throw new TypeError('Set-like iterator return must be callable');
          var closeResult = __es.call0(close,iterator);
          if (!__fsObject(closeResult)) throw new TypeError('Invalid Set-like iterator return result');
        }
        return false;
      }
    }
  }
  return true;
}}).isDisjointFrom;

// Standard method descriptors; state remains an internal GC slot. The
// helpers are not globals: called by user code, they would read any
// property they are given (docs/regexp-elision.md).
(function () {
// Each constructor gets its own @@species getter, named "get [Symbol.species]".
function species() {
  return Object.getOwnPropertyDescriptor({get [Symbol.species]() { return this; }}, Symbol.species).get;
}
function methods(constructor, names) {
  for (var i=0;i<names.length;i++) { var name=names[i]; Object.defineProperty(constructor.prototype,name,{value:constructor.prototype[name],writable:true,configurable:true,enumerable:false}); }
  Object.defineProperty(constructor.prototype,Symbol.iterator,{value:constructor.prototype[Symbol.iterator],writable:true,configurable:true,enumerable:false});
  Object.defineProperty(constructor,Symbol.species,{get:species(),configurable:true});
}
methods(Map,['set','get','has','delete','clear','keys','values','entries','forEach','getOrInsert','getOrInsertComputed']);
methods(Set,['add','has','delete','clear','keys','values','entries','forEach','union','difference','intersection','symmetricDifference','isSubsetOf','isSupersetOf','isDisjointFrom']);
})();
Object.defineProperty(Map,'name',{value:'Map',configurable:true});
Object.defineProperty(Set,'name',{value:'Set',configurable:true});
Object.defineProperty(Map,'prototype',{writable:false});
Object.defineProperty(Set,'prototype',{writable:false});

// Map.groupBy builds groups using the runtime's MapData helpers directly, so
// later changes to Map.prototype.set do not affect the static algorithm.
(function () {
  var mapConstructor = Map;
  var iteratorSymbol = Symbol.iterator;
  var call0 = __es.call0, call2 = __es.call2;
  var hash = __fsCollectionHash, equal = __fsCollectionEqual;
  var bindState = __fsCollectionBind;
  var defineProperty = Object.defineProperty, ArrayConstructor = Array;
  var setPrototypeOf = Object.setPrototypeOf;
  var defineArrayDataProperty = __es.define_array_data_property;
  var TypeErrorConstructor = TypeError, RangeErrorConstructor = RangeError;

  function createBuckets(capacity) {
    return setPrototypeOf(new ArrayConstructor(capacity), null);
  }

  function findGroup(state, key, keyHash) {
    var node = state.buckets[keyHash & state.mask];
    while (node) {
      if (node.hash === keyHash && equal(node.key, key)) return node;
      node = node.next;
    }
    return undefined;
  }
  function rehashGroups(state, capacity, slotDescriptor) {
    var buckets = createBuckets(capacity);
    var entries = [];
    var mask = capacity - 1;
    for (var i = 0; i < state.entries.length; i++) {
      var node = state.entries[i];
      var slot = node.hash & mask;
      node.next = buckets[slot];
      slotDescriptor.value = node;
      buckets[slot] = node;
      appendGroupValue(entries, i, node, slotDescriptor);
    }
    state.entries = entries;
    state.buckets = buckets;
    state.mask = mask;
  }
  function insertGroup(state, key, keyHash, group, slotDescriptor) {
    if (key === 0) key = 0;
    if ((state.size + 1) * 4 > (state.mask + 1) * 3) {
      rehashGroups(state, (state.mask + 1) * 2, slotDescriptor);
    }
    if (state.sequence >= 9007199254740991) throw new RangeErrorConstructor('Map.groupBy sequence exceeds the safe integer limit');
    var slot = keyHash & state.mask;
    var node = {key:key, value:group, hash:keyHash, sequence:state.sequence + 1, alive:true, next:state.buckets[slot]};
    slotDescriptor.value = node;
    state.buckets[slot] = node;
    appendGroupValue(state.entries, state.entries.length, node, slotDescriptor);
    state.sequence++;
    state.size++;
    return node;
  }

  function appendGroupValue(group, index, value, descriptor) {
    if (index <= 2147483647) {
      defineArrayDataProperty(group, index, value);
      return;
    }
    descriptor.value = value;
    defineProperty(group, '' + index, descriptor);
  }

  var groupBy = ({ groupBy(items, callback) {
    'use strict';
    if (items === null || items === undefined) throw new TypeErrorConstructor('Map.groupBy items must not be null or undefined');
    if (typeof callback !== 'function') throw new TypeErrorConstructor('Map.groupBy callback must be callable');

    var method = items[iteratorSymbol];
    if (method === null || method === undefined || typeof method !== 'function') {
      throw new TypeErrorConstructor('Map.groupBy items must be iterable');
    }
    var iterator = call0(method, items);
    if (iterator === null || (typeof iterator !== 'object' && typeof iterator !== 'function')) {
      throw new TypeErrorConstructor('Map.groupBy iterator must be an object');
    }
    var next = iterator.next;
    if (typeof next !== 'function') throw new TypeErrorConstructor('Map.groupBy iterator next must be callable');

    // Group by keys in an internal temporary state. Construct the public Map
    // only after all callbacks and iterator steps have completed, as required.
    var state = {kind:0, buckets:createBuckets(16), mask:15, entries:[], size:0, sequence:0};
    var index = 0;
    var descriptor = { value: undefined, writable: true, enumerable: true, configurable: true };
    var slotDescriptor = { value: undefined, writable: true, enumerable: true, configurable: true };
    while (true) {
      if (index >= 9007199254740991) {
        try { throw new TypeErrorConstructor('Map.groupBy index exceeds the safe integer limit'); }
        catch (error) {
          try {
            var close = iterator.return;
            if (close !== undefined && close !== null) {
              if (typeof close !== 'function') throw new TypeErrorConstructor('Iterator return must be callable');
              var closeResult = call0(close, iterator);
              if (closeResult === null || (typeof closeResult !== 'object' && typeof closeResult !== 'function')) {
                throw new TypeErrorConstructor('Iterator return result must be an object');
              }
            }
          } catch (ignored) {}
          throw error;
        }
      }
      var step = call0(next, iterator);
      if (step === null || (typeof step !== 'object' && typeof step !== 'function')) {
        throw new TypeErrorConstructor('Map.groupBy iterator result must be an object');
      }
      if (step.done) {
        var result = new mapConstructor();
        bindState(result, state);
        return result;
      }
      var value = step.value;
      try {
        var key = call2(callback, undefined, value, index);
        if (key === 0) key = 0;
        var keyHash = hash(key);
        var node = findGroup(state, key, keyHash);
        var group;
        if (node) {
          group = node.value;
        } else {
          group = [];
          insertGroup(state, key, keyHash, group, slotDescriptor);
        }
        var groupIndex = group.length;
        appendGroupValue(group, groupIndex, value, descriptor);
        index++;
      } catch (error) {
        try {
          var close = iterator.return;
          if (close !== undefined && close !== null) {
            if (typeof close !== 'function') throw new TypeErrorConstructor('Iterator return must be callable');
            var closeResult = call0(close, iterator);
            if (closeResult === null || (typeof closeResult !== 'object' && typeof closeResult !== 'function')) {
              throw new TypeErrorConstructor('Iterator return result must be an object');
            }
          }
        } catch (ignored) {}
        throw error;
      }
    }
  }}).groupBy;

  defineProperty(mapConstructor, 'groupBy', {
    value: groupBy, writable: true, enumerable: false, configurable: true
  });
})();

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
