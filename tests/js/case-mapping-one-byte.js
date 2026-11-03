// toUpperCase and toLowerCase map strings of units below 0x100 in Wasm when
// every unit maps to one unit below 0x100 (fs_string_case_fast); µ, ß and ÿ
// uppercase outside that range, and longer units take the general mapping.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + JSON.stringify(actual) + ' !== ' + JSON.stringify(expected));
}
function codes(s) { var out = []; for (var i = 0; i < s.length; i++) out.push(s.charCodeAt(i).toString(16)); return out.join(' '); }

// Every unit below 0x100, alone, as a literal-free string.
var expectedUpper = { 0xb5: 'Μ', 0xdf: 'SS', 0xff: 'Ÿ' };
for (var c = 0; c < 256; c++) {
  var unit = String.fromCharCode(c);
  var upper = unit.toUpperCase(), lower = unit.toLowerCase();
  var wantUpper = expectedUpper[c] || ((c >= 0x61 && c <= 0x7a) || (c >= 0xe0 && c <= 0xfe && c !== 0xf7) ? String.fromCharCode(c - 32) : unit);
  var wantLower = (c >= 0x41 && c <= 0x5a) || (c >= 0xc0 && c <= 0xde && c !== 0xd7) ? String.fromCharCode(c + 32) : unit;
  check(codes(upper), codes(wantUpper), 'upper of ' + c.toString(16));
  check(codes(lower), codes(wantLower), 'lower of ' + c.toString(16));
}

// Strings built at run time, slices of longer ones, ropes and literals.
var built = '';
for (var i = 0; i < 40; i++) built += String.fromCharCode(0x41 + (i % 26)) + 'xé';
check(built.toUpperCase().slice(0, 9), 'AXÉBXÉCXÉ', 'built string upper');
check(built.toLowerCase().slice(0, 9), 'axébxécxé', 'built string lower');
check(built.slice(30, 40).toUpperCase(), built.slice(30, 40).toUpperCase().toUpperCase(), 'upper is idempotent');
var rope = 'Hello, ' + built.slice(0, 50) + ' World';
check(rope.toLowerCase().indexOf('hello, axé'), 0, 'rope lower');
check('Plain ASCII Literal 123'.toUpperCase(), 'PLAIN ASCII LITERAL 123', 'literal upper');
check('Plain ASCII Literal 123'.toLowerCase(), 'plain ascii literal 123', 'literal lower');
check('ÀÉÎÕÜ ×÷'.toLowerCase(), 'àéîõü ×÷', 'latin-1 literal lower');
check('àéîõü ×÷'.toUpperCase(), 'ÀÉÎÕÜ ×÷', 'latin-1 literal upper');
check('straße'.toUpperCase(), 'STRASSE', 'sharp s expands');
check('maße µ'.toUpperCase(), 'MASSE Μ', 'micro sign');
check('ÿes'.toUpperCase(), 'ŸES', 'y with diaeresis');
check('ΣΑΣ abc'.toLowerCase(), 'σας abc', 'final sigma takes the general path');
check('İ'.toLowerCase(), 'i̇', 'two-byte input');
check('', ''.toUpperCase(), 'empty');
check('123 !?'.toUpperCase(), '123 !?', 'nothing changes');
var unchanged = 'already UPPER'.slice(8);
check(unchanged.toUpperCase(), 'UPPER', 'unchanged slice');
check(unchanged.toUpperCase() === unchanged, true, 'unchanged string equals the input');

// Receivers: wrappers, other values, null and undefined.
check(String.prototype.toUpperCase.call(new String('abc')), 'ABC', 'String wrapper');
check(String.prototype.toLowerCase.call(12345), '12345', 'number receiver');
check(String.prototype.toUpperCase.call(true), 'TRUE', 'boolean receiver');
check(String.prototype.toLowerCase.call({ toString: function () { return 'MiXeD'; } }), 'mixed', 'object receiver');
var threw = 0;
try { String.prototype.toUpperCase.call(null); } catch (e) { threw += e instanceof TypeError; }
try { String.prototype.toLowerCase.call(undefined); } catch (e) { threw += e instanceof TypeError; }
check(threw, 2, 'null and undefined receivers');
check('Ab'.toLocaleUpperCase(), 'AB', 'locale upper');
check('Ab'.toLocaleLowerCase(), 'ab', 'locale lower');
print('ok');
