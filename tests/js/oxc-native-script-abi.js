// A top-level BigInt literal forces a deferred whole-script helper.
var scriptABIExact = 1n;
var scriptABIVar = 3;
let scriptABILexical = 5;
const scriptABIConst = 7;
function scriptABIRead() { return scriptABILexical + scriptABIConst; }
if (scriptABIRead() !== 12 || this !== globalThis) throw new Error('script environment');
if (globalThis.scriptABIVar !== 3 || 'scriptABILexical' in globalThis) throw new Error('global records');
if (Object.getOwnPropertyDescriptor(globalThis, 'scriptABIVar').configurable) throw new Error('global var attributes');
var scriptABIOrder = [];
try {
  scriptABIOrder.push(scriptABIHoisted());
  throw 2;
} catch (e) {
  scriptABIOrder.push(e);
} finally {
  scriptABIOrder.push(3);
}
function scriptABIHoisted() { return 1; }
if (scriptABIOrder.join() !== '1,2,3' || scriptABIExact !== 1n) throw new Error('hoisting or completion');
function scriptABIFactory(v) { return () => v + scriptABIRead(); }
var scriptABIClosure = scriptABIFactory(8);
if (scriptABIClosure() !== 20) throw new Error('child scope');
print('oxc script ABI ok');
