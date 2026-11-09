function checkUint32(actual, expected) {
  if (actual !== expected || (expected === 0 && 1 / actual !== Infinity)) {
    throw new Error('uint32: ' + String(actual) + ' != ' + String(expected));
  }
}
function ordinaryUint32(value) { return value >>> (0); }
var uint32Casts = [ordinaryUint32];
// The whole-module regression runner has no dynamic compiler.
if (typeof globalThis.eval === 'function') {
  uint32Casts.push(new Function('value', 'return value >>> (0);'));
  uint32Casts.push((0, eval)('(function(value) { return value >>> 0.0; })'));
}
var uint32Inputs = [0, -0, NaN, Infinity, -Infinity, 1.75, -1.75,
  2147483648, 4294967295, 4294967296, -4294967297, 9007199254740991,
  undefined, null, true, false, '4294967295', '', 'not numeric',
  4294967295.75, -4294967295.75, 4503599627370496, -4503599627370496];
var uint32Expected = [0, 0, 0, 0, 0, 1, 4294967295,
  2147483648, 4294967295, 0, 4294967295, 4294967295,
  0, 0, 1, 0, 4294967295, 0, 0, 4294967295, 1, 0, 0];
for (var uint32Cast of uint32Casts) {
  for (var n = 0; n < uint32Inputs.length; n++) {
    checkUint32(uint32Cast(uint32Inputs[n]), uint32Expected[n]);
  }
  var log = '';
  checkUint32(uint32Cast({ valueOf: function() { log += 'v'; return {}; },
    toString: function() { log += 's'; return '-1'; } }), 4294967295);
  if (log !== 'vs') throw new Error('coercion order: ' + log);
  checkUint32(uint32Cast({ [Symbol.toPrimitive]: function(hint) {
    if (hint !== 'number') throw new Error('coercion hint');
    return -3.5;
  } }), 4294967293);
  for (var invalid of [1n, Object(1n), Symbol('uint32'), {
    valueOf: function() { throw 'uint32 sentinel'; }
  }]) {
    var threw = false;
    try { uint32Cast(invalid); }
    catch (error) {
      threw = true;
      if (error !== 'uint32 sentinel' && !(error instanceof TypeError)) throw error;
    }
    if (!threw) throw new Error('missing coercion exception');
    checkUint32(uint32Cast(3.5), 3);
  }
}
// A computed RHS must run before coercion, even when its result is zero.
var uint32State = 1, uint32Log = '';
var uint32Value = { valueOf: function() { uint32Log += 'v'; return uint32State; } };
checkUint32(uint32Value >>> (uint32Log += 'r', uint32State = -7, 0), 4294967289);
if (uint32Log !== 'rv') throw new Error('RHS/coercion order');
if (typeof globalThis.eval === 'function') {
  var uint32Rhs = new Function('value', 'rhs', 'return value >>> rhs();');
  uint32State = 2; uint32Log = '';
  checkUint32(uint32Rhs(uint32Value, function() { uint32Log += 'r'; uint32State = -9; return 0; }), 4294967287);
  if (uint32Log !== 'rv') throw new Error('dynamic RHS/coercion order');
  var uint32Shift = new Function('value', 'rhs', 'return value >>> rhs;');
  checkUint32(uint32Shift(-1, 1), 2147483647);
  checkUint32(uint32Shift(-1, 32), 4294967295);
  var source = 'function uint32Source(value) { return value >>> (0); }';
  if ((0, eval)('(' + source + ')').toString() !== source) throw new Error('uint32 source');
  var Uint32Generator = (function*() {}).constructor;
  var uint32Generator = Uint32Generator('return (yield 1) >>> 0;')();
  checkUint32(uint32Generator.next().value, 1);
  checkUint32(uint32Generator.next(-1).value, 4294967295);
  var Uint32Async = (async function() {}).constructor;
  Uint32Async('value', 'return (await value) >>> 0;')(Promise.resolve(-3.75))
    .then(function(value) { checkUint32(value, 4294967293); });
  var Uint32AsyncGenerator = (async function*() {}).constructor;
  var uint32AsyncGenerator = Uint32AsyncGenerator('return (yield 2) >>> 0;')();
  uint32AsyncGenerator.next().then(function(first) {
    checkUint32(first.value, 2);
    return uint32AsyncGenerator.next(-1);
  }).then(function(last) {
    if (!last.done) throw new Error('uint32 async generator completion');
    checkUint32(last.value, 4294967295);
  });
}
print('tier0 uint32 coercion ok');
