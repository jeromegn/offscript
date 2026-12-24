// Getters that only return a captured binding (webpack's `() => exported`,
// SWC's `function () { return exported; }`) are read without a call once
// their bodies are compiled. The binding must stay live, and everything a
// call would show must stay the same. Loops run past the tier-up threshold.
function check(actual, expected, label) {
  if (!Object.is(actual, expected)) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}
function throws(run, type, label) {
  try { run(); } catch (error) {
    if (!(error instanceof type)) throw new Error(label + ': wrong error ' + error);
    return error;
  }
  throw new Error(label + ': did not throw');
}
var HOT = 3000;
var require = {
  d: function (target, getters) {
    for (var key in getters) Object.defineProperty(target, key, { enumerable: true, get: getters[key] });
  }
};

// Live values of every representation, through assignments and closures.
function factory(exports, require) {
  'use strict';
  require.d(exports, {
    count: () => count, object: () => object, text: function () { return text; },
    empty: () => empty, nothing: () => nothing, block: () => { return late; }, set: () => set
  });
  let count = 0;
  const object = { id: 1 };
  var text = 'a';
  var empty, nothing = null, late = 0.5;
  function set(value) { count = value; text = value; empty = value; nothing = value; late = value; }
}
for (var instance = 0; instance < 3; instance++) {
  var exported = {};
  factory(exported, require);
  check(exported.empty, undefined, 'undefined binding');
  check(exported.nothing, null, 'null binding');
  check(exported.block, 0.5, 'number binding');
  var object = exported.object;
  for (var i = 0; i < HOT; i++) {
    exported.set(i);
    check(exported.count, i, 'count');
    check(exported.text, i, 'text');
    check(exported.object, object, 'object identity');
  }
  // 4 is the payload of the private uninitialized marker.
  [0, -0, 4, NaN, 1.5, 2147483648, true, false, '', 'x', null, undefined, 4n, Symbol.iterator, check].forEach(function (value) {
    exported.set(value);
    for (var key of ['count', 'text', 'empty', 'nothing', 'block']) check(exported[key], value, key);
    check({ ...exported }.count, value, 'spread');
    check(Object.create(exported).count, value, 'inherited');
    check(Reflect.get(exported, 'count', 5), value, 'Reflect.get receiver');
    check(Object.getOwnPropertyDescriptor(exported, 'count').get(), value, 'explicit call');
    check(new Proxy(exported, {}).count, value, 'proxy receiver');
  });
}

// Bindings several environments out, each closure with its own.
function nest(a) {
  return function (b) {
    var middle = b;
    { let inner = a + b;
      return { get a() { return a; }, get b() { return middle; }, get inner() { return inner; }, bump() { a++; middle++; inner++; } };
    }
  };
}
var one = nest(1)(10), two = nest(2)(20);
for (i = 0; i < HOT; i++) {
  check(one.a, 1 + i, 'one.a'); check(one.b, 10 + i, 'one.b'); check(one.inner, 11 + i, 'one.inner');
  check(two.a, 2, 'two.a'); check(two.b, 20, 'two.b'); check(two.inner, 22, 'two.inner');
  one.bump();
}

// Per-iteration bindings.
var each = [];
for (let n = 0; n < 4; n++) each.push(Object.defineProperty({}, 'n', { get: () => n }));
for (i = 0; i < HOT; i++) check(each[i & 3].n, i & 3, 'loop binding');

// The temporal dead zone throws every time, also after the getter is hot.
function dead(read, stop) {
  var target = {};
  Object.defineProperty(target, 'value', { get: () => value });
  if (stop) { read(target); return; }
  let value = 7;
  read(target);
}
for (i = 0; i < HOT; i++) dead(function (target) { check(target.value, 7, 'initialized'); }, false);
for (i = 0; i < 20; i++) {
  dead(function (target) {
    var error = throws(function () { return target.value; }, ReferenceError, 'TDZ');
    check(error.message.includes('value'), true, 'TDZ names the binding');
    throws(function () { return target.value; }, ReferenceError, 'TDZ again');
  }, true);
}

// The same functions still reflect and redefine as functions.
function reflected() {
  var held = 1;
  return Object.defineProperty({ grow() { held++; } }, 'held', { configurable: true, get: function (a, b, c) { return held; } });
}
var shown = reflected(), getter = Object.getOwnPropertyDescriptor(shown, 'held').get;
for (i = 0; i < HOT; i++) check(shown.held, 1, 'held');
check(getter.length, 3, 'arity');
check(getter.name, 'get', 'name');
check(typeof getter.prototype, 'object', 'prototype');
check(new getter() instanceof getter, true, 'construct');
var later = Object.getOwnPropertyDescriptor(reflected(), 'held').get;
check(later.length, 3, 'arity after installation');
Object.defineProperty(shown, 'held', { get: function () { return 'other'; } });
check(shown.held, 'other', 'redefined getter');
Object.defineProperty(shown, 'held', { value: 9 });
check(shown.held, 9, 'data property');

// Getters that look alike but do something else.
function lookalikes() {
  var value = 1, calls = 0;
  function touch() { calls++; return value; }
  return {
    get called() { return touch(); }, get own() { return this; }, get wrote() { return value = value + 1; },
    get member() { return value.constructor; }, get calls() { return calls; }
  };
}
var alike = lookalikes();
for (i = 0; i < HOT; i++) {
  check(alike.called, i + 1, 'called'); check(alike.own, alike, 'receiver');
  check(alike.wrote, i + 2, 'wrote'); check(alike.member, Number, 'member');
}
check(alike.calls, HOT, 'calls');
function special() {
  var value = 5;
  return [async () => value, function* () { return value; }, class { constructor() { return value; } }];
}
for (i = 0; i < HOT; i++) {
  var kinds = special().map(function (get) { return Object.defineProperty({}, 'x', { get: get }); });
  check(kinds[0].x instanceof Promise, true, 'async getter');
  check(typeof kinds[1].x.next, 'function', 'generator getter');
  if (i % 100 === 0) throws(function () { return kinds[2].x; }, TypeError, 'class getter');
}

// Only a linked runtime has a dynamic compiler. In that mode, a name
// shadowed by direct eval must not be read from the outer fixed slot.
if (typeof globalThis.eval === 'function') {
  const dynamic = globalThis.eval(`(function (code) {
    var value = 'outer';
    return (function () { eval(code); return Object.defineProperty({}, 'x', { get: () => value }); })();
  })`);
  const plain = dynamic(''), shadow = dynamic("var value = 'inner'");
  for (i = 0; i < HOT; i++) { check(plain.x, 'outer', 'eval outer'); check(shadow.x, 'inner', 'eval shadow'); }
}

// The read takes a call level: deep recursion still ends in a RangeError and
// leaves the budget as it was.
function deep(target) { return target.held + deep(target); }
var bottom = reflected();
for (i = 0; i < HOT; i++) bottom.held;
throws(function () { deep(bottom); }, RangeError, 'depth');
throws(function () { deep(bottom); }, RangeError, 'depth again');
check(bottom.held, 1, 'after overflow');
console.log('binding getters ok');
