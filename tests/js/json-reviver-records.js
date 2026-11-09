// Opaque parse records and delayed source slices must survive reentrant parses,
// callback mutations, escaped/wide input and context objects retained by users.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': expected ' + expected + ', got ' + actual);
}
var contexts = [], keys = [], holders = [];
var text = '{"a":1.50,"b":-0,"c":"\\u4e2d\\n","d":[true,null],"a":2e0}';
var result = JSON.parse({toString: function () { return text; }}, function (key, value, context) {
  keys.push(key);
  contexts.push(context);
  holders.push(this);
  // A nested parse overwrites all parser globals before later source slices.
  if (key === 'a') {
    check(JSON.parse('[7.00]', function (k, v, c) {
      if (k === '0') check(c.source, '7.00', 'nested source');
      return v;
    })[0], 7, 'nested result');
    try { JSON.parse('{"broken":'); } catch (e) { check(e.name, 'SyntaxError', 'nested failure'); }
  }
  return value;
});
check(keys.join(','), 'a,b,c,0,1,d,', 'postorder');
check(contexts[0].source, '2e0', 'duplicate source');
check(contexts[1].source, '-0', 'negative zero spelling');
check(1 / result.b, -Infinity, 'negative zero value');
check(contexts[2].source, '"\\u4e2d\\n"', 'escaped source spelling');
check(contexts[3].source, 'true', 'boolean source');
check(contexts[4].source, 'null', 'null source');
check(Object.keys(contexts[5]).length, 0, 'array context');
check(Object.keys(contexts[6]).length, 0, 'object context');
check(holders[0], result, 'object holder');
check(holders[3], result.d, 'array holder');
check(Object.getOwnPropertyDescriptor(contexts[0], 'source').writable, true, 'source writable');
check(Object.getOwnPropertyDescriptor(contexts[0], 'source').enumerable, true, 'source enumerable');
check(Object.getOwnPropertyDescriptor(contexts[0], 'source').configurable, true, 'source configurable');
contexts[0].source = 'changed';
check(contexts[1].source, '-0', 'contexts independent');

// Shared input may itself be a substring; both byte and UTF-16 offsets count
// units from that substring, including unpaired surrogates and literal quotes.
for (var wide = 0; wide < 2; wide++) {
  var unit = wide ? '\u4e2d\ud800' : '\u00e9';
  var input = '["' + unit + '",1e+02]';
  var padded = 'prefix' + input + 'suffix';
  var slice = padded.slice(6, padded.length - 6), seen = [];
  var parsed = JSON.parse(slice, function (k, v, c) {
    if (k !== '') seen.push(c.source);
    return v;
  });
  check(parsed[0], unit, 'substring value');
  check(seen[0], '"' + unit + '"', 'substring source');
  check(seen[1], '1e+02', 'substring numeric source');
}

var changed = JSON.parse('[0,1,2,{"n":3}]', function (k, v, c) {
  if (k === '0') { this[1] = -0; delete this[2]; this[3] = {n: 4}; }
  if (k === '1' || k === '2' || k === 'n') check('source' in c, false, 'mutated value has no source');
  return v;
});
check(1 / changed[1], -Infinity, 'mutation preserved');
check(2 in changed, false, 'deletion preserved');
check(changed[3].n, 4, 'replacement walked');
check(JSON.parse('123.00', function (k, v, c) { return c.source; }), '123.00', 'root primitive');
// Extending an array during the walk cannot expose private child records to
// an inherited getter. Only the actual result's missing element is observed.
var inheritedReads = 0, wrongReceiver = 0, expectedHolder;
Object.defineProperty(Array.prototype, '1', {
  configurable: true,
  get: function () { inheritedReads++; if (this !== expectedHolder) wrongReceiver++; return 9; }
});
try {
  var extended = JSON.parse('[0]', function (k, v, c) {
    if (k === '0') { expectedHolder = this; this.length = 2; }
    if (k === '1') check('source' in c, false, 'inherited value has no source');
    return v;
  });
  check(extended[1], 9, 'inherited element copied');
  check(inheritedReads, 1, 'only actual result getter');
  check(wrongReceiver, 0, 'private array never observed');
} finally { delete Array.prototype[1]; }
console.log('ok');
