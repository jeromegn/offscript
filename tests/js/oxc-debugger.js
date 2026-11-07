var debuggerCount = 0;
debugger;
function debuggerBody() { debugger; return 2; }
class DebuggerBody {
  static { debugger; debuggerCount++; }
  field = (() => { debugger; return 3; })();
  method() { debugger; return this.field; }
}
for (var debuggerIndex = 0; debuggerIndex < 4; debuggerIndex++) {
  debugger;
  debuggerCount += debuggerBody() + new DebuggerBody().method();
}
if (debuggerCount !== 21) throw Error('debugger changed control flow');
var debuggerEval = globalThis.eval;
if (typeof debuggerEval === 'function') {
  if (debuggerEval('debugger; 7') !== 7) throw Error('indirect eval completion');
  debuggerEval("if (eval('debugger; 8') !== 8) throw Error('direct eval completion');");
}
print('oxc debugger ok');
