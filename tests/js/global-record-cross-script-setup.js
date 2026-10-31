// Also evaluated before global-record-cross-script-shadow.js by tests/repl.rs.
globalThis.crossScriptRecord = 'object value';
globalThis.CrossScriptClass = 'object class';
function readCrossScriptRecord() { return crossScriptRecord; }
function writeCrossScriptRecord(value) { crossScriptRecord = value; }
function readCrossScriptClass() { return CrossScriptClass; }
for (var warmCrossScript = 0; warmCrossScript < 5; warmCrossScript++) {
  if (readCrossScriptRecord() !== 'object value' || readCrossScriptClass() !== 'object class') {
    throw new Error('cross-script warm');
  }
}
print('global record cross-script setup ok');
