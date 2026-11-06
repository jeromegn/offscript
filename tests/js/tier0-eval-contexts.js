// Ordinary whole-module hosts cannot lower direct eval. The focused Rust
// test also extracts this source to exercise the direct data entry.
var contextEval = globalThis.eval;
if (typeof contextEval === 'function') {
  contextEval(`
// tier0-context-source
function same(actual, expected, label) {
  if (actual !== expected) throw Error(label + ': ' + actual);
}
function shadowEval(eval) { return eval(4); }
function defaultEval(value = eval('3 + 4')) { return value; }
function parameterClosure(value = eval('(function () { return typeof hidden; })')) {
  var hidden = 19;
  return value;
}
function arrowEval(seed) {
  return (() => eval('this.value + seed')).call({value: 90});
}
function targetEval() { return (() => eval('new.target'))(); }
function spreadEval(seed) { return eval(...['seed + 1']); }
class ContextBase {
  constructor(value = eval('7')) { this.value = value; }
  method() { return 11; }
}
class ContextDerived extends ContextBase {
  field = eval('5');
  constructor(value) { super(value); same(eval('this.value'), value, 'derived eval'); }
  method() { return eval('super.method()'); }
}
if (typeof globalThis.eval === 'function') {
  for (var i = 0; i < 4; i++) {
    same(shadowEval(value => value + 1), 5, 'shadowed eval');
    same(defaultEval(), 7, 'parameter eval');
    same(parameterClosure()(), 'undefined', 'parameter environment');
    same(arrowEval.call({value: 2}, i), i + 2, 'arrow receiver');
    same(new targetEval(), targetEval, 'arrow new.target');
    same(spreadEval(i), i + 1, 'spread direct eval');
    var item = new ContextDerived(i);
    same(item.field, 5, 'initializer eval');
    same(item.method(), 11, 'method super eval');
  }
}
print('tier0 eval contexts ok');
// tier0-context-end
`);
} else { print('tier0 eval contexts ok'); }
