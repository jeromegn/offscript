// The script's own let, const and class bindings bypass property records,
// including reads before initialization and later class reassignment.
function check(ok, message) { if (!ok) throw new Error(message); }
function referenceError(f) {
  var caught = false;
  try { f(); } catch (error) { caught = error instanceof ReferenceError; }
  check(caught, 'lexical TDZ');
}
function readClass() { return FutureClass; }
function writeClass(value) { FutureClass = value; }
function readMutable() { return mutableLexical; }
function bumpMutable() { mutableLexical += 2; return mutableLexical++; }
function readConstant() { return constantLexical; }
function writeConstant() { constantLexical = 2; }
referenceError(readClass);
referenceError(function () { writeClass(null); });
referenceError(readMutable);
referenceError(readConstant);
globalThis.FutureClass = 'object property';
class FutureClass { static value() { return 7; } }
let mutableLexical = 1;
const constantLexical = 9;
check(readClass().value() === 7, 'class initialized');
for (var i = 0; i < 10; i++) {
  check(bumpMutable() === 3 + i * 3, 'lexical compound assignment');
  check(readMutable() === 4 + i * 3, 'lexical update');
  check(readConstant() === 9, 'constant read');
}
class ReplacementClass {}
writeClass(ReplacementClass);
check(readClass() === ReplacementClass, 'class binding is mutable');
check(globalThis.FutureClass === 'object property', 'class does not write object property');
var caughtType = false;
try { writeConstant(); } catch (error) { caughtType = error instanceof TypeError; }
check(caughtType && readConstant() === 9, 'constant write rejected');
delete globalThis.FutureClass;
check(readClass() === ReplacementClass, 'deleting object property leaves class binding');
print('global record lexicals ok');
