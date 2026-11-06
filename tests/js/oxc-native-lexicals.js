function check(actual, expected) {
  if (actual !== expected) throw new Error(actual + ' !== ' + expected);
}
function lexicalBlocks(a) {
  let x = a;
  const y = x + 1;
  { let x = y + 1; x++; a = x; }
  { const x = y + 5; a += x; }
  return x + ':' + y + ':' + a;
}
function lexicalLoop(a) {
  let sum = 0;
  for (let i = 0; i < a; i++) { const n = i * 2; sum += n; }
  return sum;
}
function loopHeadTDZ() { for (let i = i; false;) {} }
function blockTDZ() { { return typeof x; let x = 1; } }
function writeTDZ() { x = 2; let x = 1; }
function constWrite() { const x = 1; x++; }
function repeatedTDZ(a) { while (a-- > 0) { if (a === 0) return x; let x = 9; } }
function lexicalArguments(a) { { let arguments = a + 1; a += arguments; } return a + arguments[0]; }
function lexicalUndefined(a) { let undefined = a; return undefined; }
function parameterUndefined(undefined) { return undefined; }
function lexicalProperty(a) { let x = 8; a.x += x; return a.x; }
function bodyVar(a) { let x = 3; { let y = 7; var z = y + a; } return x + z; }
function caught(f, type) {
  try { f(); } catch (e) { check(e instanceof type, true); return; }
  throw new Error('expected throw');
}
for (var round = 0; round < 4; round++) {
  check(lexicalBlocks(2), '2:3:13');
  check(lexicalLoop(5), 20);
  check(lexicalArguments(4), 18);
  check(lexicalUndefined(17), 17);
  check(parameterUndefined(18), 18);
  check(lexicalProperty({x: 2}), 10);
  check(bodyVar(4), 14);
  caught(loopHeadTDZ, ReferenceError);
  caught(blockTDZ, ReferenceError);
  caught(writeTDZ, ReferenceError);
  caught(constWrite, TypeError);
  caught(function () { repeatedTDZ(2); }, ReferenceError);
}
print('oxc native lexicals ok');
