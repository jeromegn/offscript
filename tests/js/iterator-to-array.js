function check(value, label) { if (!value) throw new Error(label); }
function throwsTypeError(callback, label) {
  var error;
  try { callback(); } catch (caught) { error = caught; }
  check(error instanceof TypeError, label);
}

var method = Iterator.prototype.toArray;
var descriptor = Object.getOwnPropertyDescriptor(Iterator.prototype, 'toArray');
check(typeof method === 'function' && method.name === 'toArray' && method.length === 0,
  'method metadata');
check(descriptor.value === method && descriptor.writable && !descriptor.enumerable && descriptor.configurable,
  'method descriptor');
check(!Object.prototype.hasOwnProperty.call(method, 'prototype'), 'method is non-constructible');
throwsTypeError(function() { new method(); }, 'constructing the method throws');
throwsTypeError(function() { method.call(null); }, 'null receiver throws');
var numberNextGets = 0;
Object.defineProperty(Number.prototype, 'next', { configurable:true, get:function() { numberNextGets++; throw new Error('must not read'); } });
throwsTypeError(function() { method.call(0); }, 'number receiver throws');
check(numberNextGets === 0, 'non-object validation precedes next lookup');
delete Number.prototype.next;

var nextGets = 0, nextCalls = 0, valueGets = 0;
var iterator = {
  get next() {
    nextGets++;
    return function() {
      nextCalls++;
      if (nextCalls <= 3) return { value:nextCalls, done:0 };
      return { get value() { valueGets++; throw new Error('done value must not be read'); }, done:'done' };
    };
  }
};
var values = method.call(iterator);
check(values instanceof Array && Object.getPrototypeOf(values) === Array.prototype,
  'result is an Array');
check(values.length === 3 && values[0] === 1 && values[1] === 2 && values[2] === 3,
  'all yielded values are collected');
check(nextGets === 1 && nextCalls === 4 && valueGets === 0,
  'next is cached once and done precedes value');

throwsTypeError(function() { Iterator.prototype.toArray.call({ next:function() { return 1; } }); }, 'primitive result throws');

var fromNextGets = 0, fromNextCalls = 0;
var fromIterator = {
  get next() {
    fromNextGets++;
    var current = 0;
    return function() {
      fromNextCalls++;
      return current < 4 ? { value:++current, done:false } : { done:true };
    };
  }
};
var fromValues = Iterator.from(fromIterator).toArray();
check(fromNextGets === 1 && fromNextCalls === 5 && fromValues.join(',') === '1,2,3,4',
  'Iterator.from caches underlying next once during toArray consumption');

var inheritedSetCalls = 0;
Object.defineProperty(Array.prototype, '0', { configurable:true, set:function() { inheritedSetCalls++; } });
var withInheritedSetter = Iterator.prototype.toArray.call({
  next:function() {
    if (this.finished) return { done:true };
    this.finished = true;
    return { done:false, value:17 };
  }
});
delete Array.prototype[0];
check(inheritedSetCalls === 0 && withInheritedSetter[0] === 17,
  'result elements use CreateDataProperty semantics');

var largeIndex = 0;
var grown = Iterator.prototype.toArray.call({
  next:function() { return largeIndex < 128 ? { done:false, value:largeIndex++ } : { done:true }; }
});
check(grown.length === 128 && grown[0] === 0 && grown[127] === 127,
  'result grows across backing-array capacity boundaries');
