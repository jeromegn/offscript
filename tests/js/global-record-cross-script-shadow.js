// Runs independently too; the REPL test supplies readers whose records were
// warmed in an earlier script before these lexical declarations existed.
if (typeof readCrossScriptRecord === 'function') {
  var crossScriptTdz = false;
  try { readCrossScriptRecord(); } catch (error) { crossScriptTdz = error instanceof ReferenceError; }
  if (!crossScriptTdz) throw new Error('earlier reader must observe lexical TDZ');
}
let crossScriptRecord = 42;
class CrossScriptClass {}
if (typeof readCrossScriptRecord === 'function') {
  if (readCrossScriptRecord() !== 42 || readCrossScriptClass() !== CrossScriptClass) {
    throw new Error('earlier readers must observe later lexicals');
  }
  writeCrossScriptRecord(43);
  if (crossScriptRecord !== 43 || globalThis.crossScriptRecord !== 'object value'
      || globalThis.CrossScriptClass !== 'object class') {
    throw new Error('earlier writer must target the lexical binding');
  }
}
print('global record cross-script shadow ok');
