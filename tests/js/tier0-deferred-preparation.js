var deferredValue = 3;
class DeferredClass {
  #n = deferredValue;
  value() { return this.#n; }
}
var deferredObject = { value() { return deferredValue + 1; }, get count() { return 5; } };
var deferredRegexp = /a+/g;
async function deferredAsync() { return deferredValue; }
function* deferredGenerator() { yield deferredValue + 3; }
function deferredCreator() { return () => new.target; }
var deferredArrow = new deferredCreator();
print([new DeferredClass().value(), deferredObject.value(), deferredObject.count,
  deferredRegexp.test('aa'), deferredGenerator().next().value,
  deferredArrow() === deferredCreator].join(' '));
var deferredTemplateSite;
function deferredTag(strings, value) {
  if (deferredTemplateSite && deferredTemplateSite !== strings) throw new Error('template identity');
  deferredTemplateSite = strings;
  return strings[0] + value + strings[1];
}
function deferredTemplate(value) { return deferredTag`a${value}b`; }
print([deferredTemplate(1), deferredTemplate(2), deferredTemplate(3)].join(' '));
var deferredIndirectEval = globalThis.eval;
if (typeof deferredIndirectEval === 'function') {
  var deferredEvalCreator = deferredIndirectEval('(function(){ var x = 7; return () => eval("x"); })');
  print(deferredEvalCreator()());
} else { print(7); }
