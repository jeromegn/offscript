function same(actual, expected, label) {
  if (!Object.is(actual, expected)) throw new Error(label + ': ' + actual + ' != ' + expected);
}
function scan(text, rounds, index) {
  let sum = 0, i = 0;
  while (i < rounds) {
    let code = text.charCodeAt(index);
    if (code > 65535) code = code - 1;
    sum += code;
    i++;
  }
  return sum;
}
function write(text, destination, step) {
  let i = 0, written = 0;
  while (i < 4) {
    let code = text.charCodeAt(i);
    if (code > 1000000000000000) code = code - 1;
    destination[written] = code;
    written += step;
    i++;
  }
  return written;
}
for (let i = 0; i < 40; i++) {
  same(scan('abcd', 3, 0), 291, 'numeric intrinsic result');
  same(scan('\u1234', 3, 0.75), 13980, 'fractional index truncates');
}
same(scan('abc', 3, -1), NaN, 'negative index');
same(scan('abc', 3, 100), NaN, 'out of bounds');
same(scan('abc', 3, NaN), 291, 'NaN index');
same(scan({charCodeAt: function() { return 12; }}, 3, 0), 36, 'custom receiver');
let original = String.prototype.charCodeAt;
let value;
String.prototype.charCodeAt = function() { return value; };
for (let item of [undefined, null, '7', 3.5, -0, NaN, -17, 4294967297]) {
  value = item;
  // Match exactly the order of the loop's numeric comparison then addition.
  let expected = 0;
  for (let i = 0; i < 3; i++) { let c = item; if (c > 65535) c = c - 1; expected += c; }
  same(scan('x', 3, 0), expected, 'replacement result ' + String(item));
}
let effects = '';
value = {valueOf: function() { effects += 'v'; return 7; }};
same(scan('x', 3, 0), 21, 'object replacement result');
same(effects, 'vvvvvv', 'conversion happens at each original operation');
value = Symbol('code');
let threw = false;
try { scan('x', 1, 0); } catch (error) { threw = error instanceof TypeError; }
same(threw, true, 'Symbol comparison throws');
value = 4n;
threw = false;
try { scan('x', 1, 0); } catch (error) { threw = error instanceof TypeError; }
same(threw, true, 'BigInt plus Number throws');
for (let item of [NaN, -1, 257, 4294967297, -0, undefined, null]) {
  value = item;
  let bytes = new Uint8Array(4);
  same(write('x', bytes, 1), 4, 'local store index');
  let expected = new Uint8Array(1); expected[0] = item;
  for (let i = 0; i < 4; i++) same(bytes[i], expected[0], 'ToUint8 conversion');
}
value = 19;
let fractional = new Uint8Array(4);
same(write('x', fractional, 0.5), 2, 'index becomes fractional');
same(Array.from(fractional).join(','), '19,19,0,0', 'non-integer indices do not store');
let ordinary = {};
write('x', ordinary, 0.5);
same(ordinary['0.5'], 19, 'fractional ordinary property fallback');
let changed = new Uint8Array(4);
let calls = 0;
value = {valueOf: function() { if (++calls === 2) changed.buffer.transfer(); return 8; }};
write('x', changed, 1);
same(changed.length, 0, 'detach during store conversion');
String.prototype.charCodeAt = original;
// An immediately consumed split intrinsic must also distinguish undefined
// from its private null Number tag when a replacement returns it.
String.prototype.charCodeAt = function() { return undefined; };
function immediate() { return 'x'.charCodeAt(0) + 1; }
same(immediate(), NaN, 'undefined split fallback marker');
String.prototype.charCodeAt = original;
console.log('generic loop intrinsic pairs ok');
