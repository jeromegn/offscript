// Astral source prefix: 🧪
function eq(a, b) { if (a !== b) throw new Error(a + ' !== ' + b); }
var previous, calls = 0;
function tag(strings, value) {
  eq(Object.isFrozen(strings), true); eq(Object.isFrozen(strings.raw), true);
  if (previous !== undefined) eq(strings, previous);
  previous = strings; calls++;
  eq(strings[0], 'a\n'); eq(strings.raw[0], 'a\\n');
  eq(strings[1].charCodeAt(0), 0xd800); eq(strings.raw[1], '\\ud800');
  return value;
}
function invalid(strings) { eq(strings[0], undefined); eq(strings.raw[0], '\\unicode'); return strings; }
function sites() {
  for (var n = 0; n < 4; n++) eq(tag`a\n${n}\ud800`, n);
  var first = invalid`\unicode`, second = invalid`\unicode`;
  eq(first === second, false);
}
sites(); eq(calls, 4);
print('oxc template islands ok');
