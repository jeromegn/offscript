// Borrowed-frame islands must preserve key coercion, spreads and method homes.
// Astral prefix checks the byte/UTF-16 source seam: 🧪
function eq(a, b) { if (a !== b) throw new Error(String(a) + ' !== ' + String(b)); }
var symbol = Symbol('method');
var parent = { base: 10 };
function make(seed) {
  var log = [];
  var key = { toString() { log.push('key'); return 'value'; } };
  var source = { get copied() { log.push('spread'); return seed; } };
  var object = {
    __proto__: parent,
    [key]: (log.push('value'), seed),
    ...source,
    [symbol](n) { return this.value + n + super.base; },
    get ['read' + seed]() { return this.value; },
    set ['read' + seed](n) { this.value = n; },
    ['__proto__']: seed,
    ...null,
    ...undefined,
    ['C' + seed]: class { read() { return seed; } },
    ['f' + seed]: function () { return seed; },
    ...{ copied: seed + 1 }
  };
  eq(log.join(','), 'key,value,spread');
  eq(Object.getPrototypeOf(object), parent);
  eq(object.__proto__, seed);
  eq(object.copied, seed + 1);
  eq(object[symbol](2), seed + 12);
  eq(object[symbol].name, '[method]');
  eq(Object.hasOwn(object[symbol], 'prototype'), false);
  eq(object['read' + seed], seed);
  var descriptor = Object.getOwnPropertyDescriptor(object, 'read' + seed);
  descriptor.set.call(object, 20);
  eq(object.value, 20);
  eq(descriptor.get.name, 'get read' + seed);
  eq(descriptor.set.name, 'set read' + seed);
  eq(object['C' + seed].name, 'C' + seed);
  eq(new object['C' + seed]().read(), seed);
  eq(object['f' + seed].name, 'f' + seed);
  eq(object['f' + seed](), seed);
  eq(Object.keys(object).join(','), 'value,copied,read' + seed + ',__proto__,C' + seed + ',f' + seed);
  return object;
}
var first;
for (var i = 0; i < 4; ++i) {
  var object = make(i);
  if (i === 0) first = object;
}
eq(first[symbol](1), 31);
function abrupt(effects) {
  var key = { toString() { effects.push('key'); throw 7; } };
  return { [key]: effects.push('value'), method() {} };
}
for (var i = 0; i < 4; ++i) {
  var effects = [];
  try {
    abrupt(effects);
  } catch (e) { eq(e, 7); }
  eq(effects.join(','), 'key');
}
print('oxc object island keys ok');
