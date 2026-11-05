// Each marker begins another classic script in the linked embedding regression.
var linkedGlobal = 1;
let linkedLexical = 10;
const linkedConstant = 20;
function linkedTierProbe(v) { return 40 + v; }
function linkedRead(v) { return linkedGlobal + linkedLexical + linkedConstant + v; }
function linkedFactory(v) { let captured = v; return function (n) { return ++captured + n + linkedLexical; }; }
var linkedLongKey = 'q'.repeat(80) + 'MapLocalTiered';
var linkedLongObject = {}; linkedLongObject[linkedLongKey] = 99;
var linkedIdentity = linkedRead;
var linkedClosure = linkedFactory(1);
if (linkedTierProbe(2) !== 42) throw Error('first call');
print('initial ' + linkedRead(0));
// LINKED SCRIPT
function linkedLongValue() { return 'qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqMapLocalTiered'; }
function linkedCaller(v) { linkedGlobal++; linkedLexical++; return linkedRead(v); }
if (linkedIdentity !== linkedRead || linkedClosure(1) !== 13) throw Error('identity/capture');
print('second ' + linkedCaller(1));
function linkedClassFactory(v) {
  class Base { constructor(n) { this.value = n; } method() { return this.value; } }
  class Child extends Base { extra = v; method() { return super.method() + this.extra; } }
  return new Child(v);
}
var linkedClass = linkedClassFactory(3);
var linkedString = 'relocated string';
function linkedControl(n) {
  let result = 0;
  for (let i = 0; i < n; i++) result += i;
  return {result: result, text: linkedString};
}
function linkedTemplate() { return linkedTag`cached`; }
function linkedTag(strings) { return strings; }
var linkedTemplateFirst = linkedTemplate();
// LINKED SCRIPT
if (linkedTierProbe(2) !== 42 || linkedIdentity !== linkedRead) throw Error('healing identity');
print('third ' + linkedCaller(2) + ' ' + linkedClosure(1));
if (linkedClass.method() !== 6 || linkedClassFactory(4).method() !== 8) throw Error('class');
if (linkedControl(4).result !== 6 || linkedControl(3).text !== 'relocated string') throw Error('relocated operands');
if (linkedTemplate() !== linkedTemplateFirst) throw Error('template identity');
if (globalThis.linkedLexical !== undefined || linkedLexical !== 12) throw Error('lexical/global separation');
if (linkedLongObject[linkedLongValue()] !== 99 || linkedLongValue() !== linkedLongKey) throw Error('map-local bytecode value');
print('linked units passed');
