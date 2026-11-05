var dataOnlyEval = globalThis.eval, dataOnlyCounter = 0;
// Whole-module artifacts have no dynamic compiler. Linked corpus runs this block.
if (typeof dataOnlyEval === 'function') {
for (var i = 0; i < 4; i++) {
  if (dataOnlyEval('dataOnlyCounter += 1') !== i + 1) throw new Error('cached side effect');
}
var dataOnlySource = '({ answer: dataOnlyCounter + 38, values: [true, null, "text"] })';
var dataOnlyFirst = dataOnlyEval(dataOnlySource), dataOnlySecond = dataOnlyEval(dataOnlySource);
if (dataOnlyFirst === dataOnlySecond || dataOnlyFirst.values === dataOnlySecond.values) throw new Error('fresh values');
if (dataOnlySecond.answer !== 42 || dataOnlySecond.values[2] !== 'text') throw new Error('object result');
if (dataOnlyEval('this') !== globalThis) throw new Error('global this');
try { dataOnlyEval('noSuchDataOnlyEvalName.property'); throw new Error('missing throw'); }
catch (error) { if (error.name !== 'ReferenceError') throw error; }
if (dataOnlyEval('dataOnlyCounter') !== 4) throw new Error('after exception');
}
print('data-only eval ok');
