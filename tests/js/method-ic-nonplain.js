// Regression tests for non-plain method inline caches and direct intrinsics
// on RegExp, primitive String / StaticString, and Array receivers.

function eq(actual, expected, label) {
  if (!Object.is(actual, expected)) {
    throw new Error(label + ': expected ' + String(expected) + ', got ' + String(actual));
  }
}

function isNaNVal(v, label) {
  if (typeof v !== 'number' || v === v) {
    throw new Error(label + ': expected NaN, got ' + String(v));
  }
}

function throwsType(fn, label) {
  let threw = false;
  try {
    fn();
  } catch (e) {
    threw = e instanceof TypeError;
    if (!threw) throw new Error(label + ': expected TypeError, got ' + e);
  }
  if (!threw) throw new Error(label + ': expected TypeError, did not throw');
}

// 1. Compact RegExp own `lastIndex` descriptor, reflection, and transitions.
{
  const reLit = /["&<]/;
  const reCtor = new RegExp('["&<]', 'g');
  for (const [name, re] of [['literal', reLit], ['ctor', reCtor]]) {
    const desc = Object.getOwnPropertyDescriptor(re, 'lastIndex');
    eq(desc.value, 0, name + ' lastIndex value');
    eq(desc.writable, true, name + ' lastIndex writable');
    eq(desc.enumerable, false, name + ' lastIndex enumerable');
    eq(desc.configurable, false, name + ' lastIndex configurable');
    eq(Object.keys(re).join(','), '', name + ' Object.keys');
    eq(Object.getOwnPropertyNames(re).join(','), 'lastIndex', name + ' getOwnPropertyNames');
    eq(Reflect.ownKeys(re).join(','), 'lastIndex', name + ' Reflect.ownKeys');
    eq(re.propertyIsEnumerable('lastIndex'), false, name + ' propertyIsEnumerable');
    throwsType(() => { 'use strict'; delete re.lastIndex; }, name + ' delete lastIndex');
  }

  // Global / sticky lastIndex updates and non-number lastIndex coercion.
  const g = /ab/g;
  eq(g.test('xxabxxab'), true, 'global match 1');
  eq(g.lastIndex, 4, 'global lastIndex 1');
  eq(g.test('xxabxxab'), true, 'global match 2');
  eq(g.lastIndex, 8, 'global lastIndex 2');
  eq(g.test('xxabxxab'), false, 'global match 3 miss');
  eq(g.lastIndex, 0, 'global lastIndex reset');

  let coercions = 0;
  const nonNumRe = /["&<]/;
  nonNumRe.lastIndex = { valueOf() { coercions++; return 0; } };
  for (let i = 0; i < 50; i++) {
    eq(nonNumRe.test('hello & world'), true, 'non-number lastIndex match');
  }
  eq(coercions, 50, 'non-number lastIndex ToLength called every time');

  // Subject ToString runs before observing exec / lastIndex.
  const order = [];
  const orderRe = /["&<]/g;
  orderRe.lastIndex = { valueOf() { order.push('lastIndex'); return 0; } };
  eq(orderRe.test({ toString() { order.push('toString'); return 'a<b'; } }), true, 'ToString order');
  eq(order.join(','), 'toString,lastIndex', 'ToString precedes lastIndex');

  // Freezing / making lastIndex non-writable via Object.defineProperty.
  const ro = /a/g;
  Object.defineProperty(ro, 'lastIndex', { value: 0, writable: false });
  eq(Object.getOwnPropertyDescriptor(ro, 'lastIndex').writable, false, 'ro writable false');
  throwsType(() => ro.test('a'), 'global test on non-writable lastIndex throws');
  throwsType(() => { 'use strict'; ro.lastIndex = 1; }, 'strict assign non-writable lastIndex');

  const roNonGlobal = /["&<]/;
  Object.defineProperty(roNonGlobal, 'lastIndex', { value: 2, writable: false });
  for (let i = 0; i < 50; i++) {
    eq(roNonGlobal.test('plain'), false, 'non-global non-writable lastIndex miss');
    eq(roNonGlobal.test('a&b'), true, 'non-global non-writable lastIndex hit');
  }
  eq(roNonGlobal.lastIndex, 2, 'non-global leaves non-writable lastIndex intact');

  // Adding extra own properties transitions compact RegExp cleanly.
  const ext = /["&<]/;
  ext.tag = 'html';
  eq(Object.keys(ext).join(','), 'tag', 'extended RegExp enumerable keys');
  eq(Object.getOwnPropertyNames(ext).join(','), 'lastIndex,tag', 'extended RegExp own names');
  for (let i = 0; i < 50; i++) {
    eq(ext.test('safe'), false, 'extended RegExp miss');
    eq(ext.test('x"y'), true, 'extended RegExp hit');
  }
}

// 2. RegExp method IC & .test() intrinsic invalidations (instance test/exec, prototype exec/test).
{
  function callTest(re, s) {
    return re.test(s);
  }

  const r1 = /["&<]/;
  const r2 = /[\s\n\\/='"\0<>]/;
  for (let i = 0; i < 200; i++) {
    eq(callTest(r1, ' SKU-1000 '), false, 'warm r1 miss');
    eq(callTest(r1, 'a&b'), true, 'warm r1 hit');
    eq(callTest(r2, 'data-sku'), false, 'warm r2 miss');
    eq(callTest(r2, 'bad=attr'), true, 'warm r2 hit');
  }

  // Own .test override on an instance at the already-warmed call site.
  const ownTestRe = /["&<]/;
  ownTestRe.test = function (s) { return 'own:' + s; };
  eq(callTest(ownTestRe, 'abc'), 'own:abc', 'instance .test override');
  eq(callTest(r1, 'a<b'), true, 'r1 still works after polymorphic ownTestRe');

  // Own .exec override on an instance must be observed by RegExp.prototype.test.
  let ownExecCalls = 0;
  const ownExecRe = /["&<]/;
  ownExecRe.exec = function (s) {
    ownExecCalls++;
    return s === 'hit' ? ['hit'] : null;
  };
  for (let i = 0; i < 20; i++) {
    eq(callTest(ownExecRe, 'a&b'), false, 'instance .exec override miss');
    eq(callTest(ownExecRe, 'hit'), true, 'instance .exec override hit');
  }
  eq(ownExecCalls, 40, 'instance .exec override call count');

  // Prototype .exec override invalidates intrinsic fast path cleanly.
  const origExec = RegExp.prototype.exec;
  let protoExecCalls = 0;
  RegExp.prototype.exec = function (s) {
    protoExecCalls++;
    return s.indexOf('!') >= 0 ? ['!'] : null;
  };
  eq(callTest(r1, 'a&b'), false, 'proto .exec override overrides pattern');
  eq(callTest(r1, 'bang!'), true, 'proto .exec override matches !');
  eq(protoExecCalls, 2, 'proto .exec call count');
  RegExp.prototype.exec = origExec;
  eq(callTest(r1, 'a&b'), true, 'restored RegExp.prototype.exec');

  // Prototype .test accessor reconfiguration bumps watch epoch and invokes getter.
  const origTestDesc = Object.getOwnPropertyDescriptor(RegExp.prototype, 'test');
  let testGetterThis = null;
  Object.defineProperty(RegExp.prototype, 'test', {
    get() {
      testGetterThis = this;
      return function () { return 'getter-test'; };
    },
    configurable: true,
  });
  eq(callTest(r1, 'a&b'), 'getter-test', 'RegExp.prototype.test getter');
  eq(testGetterThis, r1, 'RegExp.prototype.test getter receiver');
  Object.defineProperty(RegExp.prototype, 'test', origTestDesc);
  eq(callTest(r1, 'a&b'), true, 'restored RegExp.prototype.test');
}

// 3. Primitive $String / $StaticString method IC & charCodeAt / codePointAt fast paths.
{
  function readCode(s, idx) {
    return s.charCodeAt(idx);
  }
  function sumCodes(s) {
    let sum = 0;
    for (let i = 0; i < s.length; i++) {
      sum = (sum + s.charCodeAt(i)) | 0;
    }
    return sum;
  }

  const staticAscii = 'Hello, Offscript! "&<';
  const dynAscii = ('Hello, ' + 'Offscript!').slice(0) + ' "&<';
  const slicedAscii = ('___' + dynAscii + '___').slice(3, 3 + dynAscii.length);
  // Rope built via repeated concatenation without flattening before charCodeAt.
  let rope = 'A';
  for (let i = 0; i < 40; i++) rope += String.fromCharCode(65 + (i % 26)) + '0123456789';

  // Latin-1 (> 127, <= 255) and UTF-16 (> 255 + surrogate pair U+1F600 = D83D DE00).
  const latin1 = 'caf\u00e9-\u00ff';
  const utf16 = 'A\u2603\uD83D\uDE00Z';

  for (let i = 0; i < 200; i++) {
    eq(sumCodes(staticAscii), sumCodes(dynAscii), 'static vs dyn sum');
    eq(sumCodes(slicedAscii), sumCodes(staticAscii), 'sliced sum');
    eq(readCode(rope, 0), 65, 'rope start');
    eq(readCode(rope, rope.length - 1), 57, 'rope end');
    eq(readCode(latin1, 3), 0xe9, 'latin1 e-acute');
    eq(readCode(latin1, 5), 0xff, 'latin1 0xff');
    eq(readCode(utf16, 1), 0x2603, 'utf16 snowman');
    eq(readCode(utf16, 2), 0xd83d, 'utf16 high surrogate');
    eq(readCode(utf16, 3), 0xde00, 'utf16 low surrogate');
    eq(readCode(utf16, 4), 90, 'utf16 trailing Z');
    eq(utf16.codePointAt(2), 0x1f600, 'codePointAt surrogate pair');
    eq(utf16.codePointAt(3), 0xde00, 'codePointAt lone trail');
  }

  // OOB NaN and non-integer / non-number index coercions.
  isNaNVal(readCode(staticAscii, -1), 'negative OOB');
  isNaNVal(readCode(staticAscii, staticAscii.length), 'length OOB');
  isNaNVal(readCode(staticAscii, 1e20), 'huge OOB');
  isNaNVal(readCode(staticAscii, Infinity), 'Infinity OOB');
  isNaNVal(readCode(staticAscii, -Infinity), '-Infinity OOB');
  isNaNVal(readCode('', 0), 'empty string OOB');
  eq(readCode('XYZ', -0.0), 88, '-0 index');
  eq(readCode('XYZ', -0.7), 88, '-0.7 truncates to 0');
  eq(readCode('XYZ', 1.9), 89, '1.9 truncates to 1');
  eq(readCode('XYZ', NaN), 88, 'NaN index -> 0');
  eq(readCode('XYZ', undefined), 88, 'undefined index -> 0');
  eq(readCode('XYZ', '2'), 90, 'string index -> 2');
  eq(readCode('XYZ', { valueOf() { return 1; } }), 89, 'object valueOf index -> 1');

  // Mutating String.prototype.charCodeAt invalidates IC & intrinsic cleanly.
  const origCharCodeAt = String.prototype.charCodeAt;
  String.prototype.charCodeAt = function (i) { return 10000 + i; };
  eq(readCode('ABC', 2), 10002, 'patched String.prototype.charCodeAt');
  eq(sumCodes('ABC'), 30003, 'patched sumCodes');
  String.prototype.charCodeAt = origCharCodeAt;
  eq(readCode('ABC', 2), 67, 'restored String.prototype.charCodeAt');

  // Accessor on String.prototype.charCodeAt.
  const origCharDesc = Object.getOwnPropertyDescriptor(String.prototype, 'charCodeAt');
  Object.defineProperty(String.prototype, 'charCodeAt', {
    get() { return function () { return 4242; }; },
    configurable: true,
  });
  eq(readCode('ABC', 0), 4242, 'accessor String.prototype.charCodeAt');
  Object.defineProperty(String.prototype, 'charCodeAt', origCharDesc);
  eq(readCode('ABC', 0), 65, 'restored descriptor String.prototype.charCodeAt');

  // Member evaluation (RequireObjectCoercible & getter) must precede argument side effects.
  function evalOrderNull(s) {
    let local = 0;
    try {
      return s.charCodeAt(++local);
    } catch (e) {
      return local;
    }
  }
  eq(evalOrderNull(null), 0, 'null receiver throws before ++local argument');
  eq(evalOrderNull(undefined), 0, 'undefined receiver throws before ++local argument');
}

// 4. $Array watched-prototype method IC & invalidations (own .map, prototype mutation).
{
  function runMap(a) {
    return a.map((x) => x * 2);
  }
  function runSlice(a) {
    return a.slice(1, 3);
  }

  for (let i = 0; i < 200; i++) {
    eq(runMap([1, 2, 3]).join(','), '2,4,6', 'warm array map');
    eq(runSlice([10, 20, 30, 40]).join(','), '20,30', 'warm array slice');
  }

  // Array with own `.map` property MUST shadow Array.prototype.map!
  const withOwnMap = [1, 2, 3];
  withOwnMap.map = function (fn) { return ['own', fn(9)]; };
  eq(runMap(withOwnMap).join(','), 'own,18', 'array with own .map');

  // Array with unrelated own property still inherits Array.prototype.map.
  const withTag = [4, 5];
  withTag.tag = 'meta';
  eq(runMap(withTag).join(','), '8,10', 'array with own .tag');

  // Mutating Array.prototype.map invalidates watched IC cleanly.
  const origMap = Array.prototype.map;
  Array.prototype.map = function () { return ['patched-map']; };
  eq(runMap([1, 2, 3]).join(','), 'patched-map', 'patched Array.prototype.map');
  Array.prototype.map = origMap;
  eq(runMap([1, 2, 3]).join(','), '2,4,6', 'restored Array.prototype.map');

  // Accessor on Array.prototype.map.
  const origMapDesc = Object.getOwnPropertyDescriptor(Array.prototype, 'map');
  Object.defineProperty(Array.prototype, 'map', {
    get() { return function () { return ['getter-map']; }; },
    configurable: true,
  });
  eq(runMap([1, 2, 3]).join(','), 'getter-map', 'accessor Array.prototype.map');
  Object.defineProperty(Array.prototype, 'map', origMapDesc);
  eq(runMap([1, 2, 3]).join(','), '2,4,6', 'restored descriptor Array.prototype.map');

  // Custom prototype on an Array instance.
  const customProtoArr = [7, 8];
  Object.setPrototypeOf(customProtoArr, {
    map(fn) { return ['custom-proto', fn(this[0])]; },
  });
  eq(runMap(customProtoArr).join(','), 'custom-proto,14', 'Array with custom __proto__');
}

console.log('ok');
