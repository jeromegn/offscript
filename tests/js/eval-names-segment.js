// Evals that make new canonical names (property keys, global bindings) keep
// only those names; the rest of each unit is reclaimed and reused, and the
// name table and its index move as they grow (docs/eval-direct-path.md).
// Objects, keys and globals from early evals must stay correct after many
// later evals that reuse the freed memory.
var log = [];
function check(actual, expected, label) { if (actual !== expected) log.push(label + ': ' + actual + ' !== ' + expected); }
if (typeof globalThis.eval === 'function') {
  var indirect = globalThis.eval;
  var kept = [];
  var sum = 0;
  for (var i = 0; i < 6000; i++) {
    var o = indirect('({ key' + i + ': ' + i + ', "str key ' + i + '": "v' + i + '", shared: ' + (i % 7) + ' })');
    sum += o['key' + i] + o.shared;
    if (i % 500 === 0) kept.push(o);
    if (i % 1000 === 0) indirect('var globalName' + i + ' = "g' + i + '";');
    if (i % 1500 === 0) kept.push(new Function('p', 'return { fnKey' + i + ': p + ' + i + ' };'));
  }
  check(sum, 18014997, 'sum');
  for (var k = 0; k < kept.length; k++) {
    var item = kept[k];
    if (typeof item === 'function') {
      var n = Number(item.toString().match(/fnKey(\d+)/)[1]);
      check(item(1)['fnKey' + n], n + 1, 'Function key ' + n);
    } else {
      var j = Number(Object.keys(item)[0].slice(3));
      check(item['key' + j], j, 'key ' + j);
      check(item['str key ' + j], 'v' + j, 'string key ' + j);
      check(Object.keys(item).join(','), 'key' + j + ',str key ' + j + ',shared', 'keys ' + j);
    }
  }
  for (var g = 0; g < 6000; g += 1000) check(globalThis['globalName' + g], 'g' + g, 'global ' + g);
  var late = {}; late['key' + 4321] = 1;
  check(Object.keys(late)[0], 'key4321', 'late key text');
}
print(log.length ? log.join('\n') : 'eval names segment ok');
