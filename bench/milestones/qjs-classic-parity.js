// Supplementary helper acceptance fixture; compare stock/source/bytecode stdout.
if (this !== globalThis) throw new Error('not a classic global script');
var qjsClassicGlobal = 17;
function qjsClassicNamed(a, b) { return a + b; }
if (globalThis.qjsClassicGlobal !== 17 || globalThis.qjsClassicNamed !== qjsClassicNamed)
  throw new Error('classic global declarations changed');
if (qjsClassicNamed.name !== 'qjsClassicNamed' || qjsClassicNamed.length !== 2)
  throw new Error('function metadata changed');
if (argv0 !== execArgv[0] || execArgv[1] !== '--script' ||
    JSON.stringify(execArgv.slice(2)) !== JSON.stringify(scriptArgs))
  throw new Error('transport arguments leaked into program arguments');
var qjsClassicDescriptor = Object.getOwnPropertyDescriptor(globalThis, 'qjsClassicGlobal');
var qjsClassicNavigator = Object.getOwnPropertyDescriptor(globalThis, 'navigator');
print('CLASSIC', JSON.stringify({
  topLevelThis: this === globalThis,
  variable: [qjsClassicDescriptor.value, qjsClassicDescriptor.writable,
             qjsClassicDescriptor.enumerable, qjsClassicDescriptor.configurable],
  name: qjsClassicNamed.name, length: qjsClassicNamed.length,
  source: Function.prototype.toString.call(qjsClassicNamed),
  navigator: [qjsClassicNavigator.writable, qjsClassicNavigator.enumerable,
              qjsClassicNavigator.configurable, navigator.userAgent,
              Object.prototype.toString.call(navigator)],
  args: scriptArgs
}));
eval('var qjsClassicEval = 23');
if (globalThis.qjsClassicEval !== 23) throw new Error('dynamic eval changed');
function qjsClassicThrow() { throw new Error('original filename retained'); }
try { qjsClassicThrow(); } catch (error) { print('STACK', error.stack); }
Promise.resolve().then(function () { print('CLASSIC_JOB', qjsClassicNamed(2, 3)); });
import('qjs:std').then(function (std) {
  print('CLASSIC_MODULE', typeof std.out.flush, typeof std.evalScript);
});
