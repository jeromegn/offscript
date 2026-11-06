function mergedCheck(value, expected) {
  if (!Object.is(value, expected)) throw Error('merged recipe: ' + value);
}
var mergedIndirect = globalThis.eval;
function mergedFactory(seed) {
  var Local = class { field = seed; read() { return this.field; } };
  return { value: new Local(), regex: /a+/g, numbers: [-0, 0.3, 65537] };
}
var mergedFirst = mergedFactory(4), mergedSecond = mergedFactory(7);
mergedFirst.regex.lastIndex = 2;
mergedCheck(mergedSecond.regex.lastIndex, 0);
mergedCheck(mergedFirst.value.read(), 4);
mergedCheck(mergedSecond.value.read(), 7);
mergedCheck(mergedSecond.numbers[0], -0);
mergedCheck(mergedSecond.numbers[1], 0.3);
mergedCheck(mergedSecond.numbers[2], 65537);
// Keep direct eval syntax out of whole-module lowering.
if (typeof mergedIndirect === 'function') {
mergedIndirect(`
function mergedCaller(seed) {
  var local = seed;
  var value = eval('local = local + 1; this.tag;');
  mergedCheck(value, this.tag);
  mergedCheck(local, seed + 1);
  mergedCheck(eval('new.target'), new.target);
  mergedCheck(eval('"use strict"; var privateName = 0.3; privateName;'), 0.3);
  mergedCheck(typeof privateName, 'undefined');
  return eval('var introduced = local; function readIntroduced() { return introduced; } readIntroduced');
}
`);
var mergedSaved = mergedCaller.call({ tag: 9 }, 3);
for (var mergedI = 0; mergedI < 5; mergedI++) {
  mergedCheck(mergedCaller.call({ tag: mergedI }, mergedI)(), mergedI + 1);
  mergedCheck(mergedFactory(mergedI).value.read(), mergedI);
}
mergedCheck(mergedSaved(), 4);
new mergedCaller(10);
mergedCheck(mergedIndirect('1; var mergedEmpty;'), 1);
mergedCheck(mergedIndirect('mergedIndirect("2; var mergedNested;"); 3;'), 3);
mergedCheck(mergedIndirect('(/a/g).test("a")'), true);
mergedCheck(mergedIndirect('"use strict"; var hidden = 65537; hidden;'), 65537);
mergedCheck(typeof hidden, 'undefined');
try { mergedIndirect('throw 4'); } catch (value) { mergedCheck(value, 4); }
mergedCheck(mergedIndirect('0.3'), 0.3);
}
print('merged setup and eval recipes ok');
