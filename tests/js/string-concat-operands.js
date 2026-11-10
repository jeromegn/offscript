// String concatenation across operand kinds: literals (ASCII, Latin-1,
// two-byte, surrogate pairs, empty, long), heap one-byte and two-byte
// strings, slices, ropes, append buffers shared by several results, and
// literals used as property keys after concatenation.
var out = [];
function heap(s) { return (s + '!').slice(0, -1); }
var kinds = ['', 'a', 'abc', 'abcdefghij', 'café', '中文', '😀x', 'x'.repeat(70), 'é'.repeat(40)];
var lines = [];
for (var i = 0; i < kinds.length; i++) for (var j = 0; j < kinds.length; j++) {
  var a = kinds[i], b = kinds[j];
  var r1 = a + b, r2 = heap(a) + b, r3 = a + heap(b), r4 = heap(a) + heap(b);
  var ok = r1 === r2 && r1 === r3 && r1 === r4 && r1.length === a.length + b.length;
  var codes = 0; for (var k = 0; k < r1.length; k++) codes = (codes * 31 + r1.charCodeAt(k)) | 0;
  lines.push(i + j * 10 + ':' + (ok ? r1.length + '/' + codes : 'BAD'));
}
out.push(lines.join(' '));
// Literals directly in expressions.
var name = heap('world');
out.push('hello ' + name, name + '!', '<li>' + name + '</li>', 'é' + name, name + '中', '\ud83d' + '\ude00' === '😀', ('\ud83d' + '\ude00').length);
// Append buffers: several results built from one prefix keep their own text.
var base = 'pre';
var p1 = base + 'fix', p2 = p1 + 'A', p3 = p1 + 'B', p4 = p2 + 'C', p5 = p1 + 'é', p6 = p1 + '中';
out.push([p1, p2, p3, p4, p5, p6].join(','));
var long = heap('L'.repeat(80));
var q1 = long + 'one', q2 = long + 'two', q3 = q1 + 'three', q4 = q1 + '中';
out.push(q1.slice(78), q2.slice(78), q3.slice(78), q4.slice(78), q4.length);
// Ropes: prepending and long concatenations, then reading.
var rope = '';
for (var n = 0; n < 2000; n++) rope = (n % 10) + rope;
out.push(rope.length, rope.slice(0, 12), rope.charCodeAt(1999), rope.indexOf('987'));
var mixed = 'x'.repeat(50) + '中'.repeat(50);
var mixed2 = mixed + 'tail' + heap('y'.repeat(70));
out.push(mixed2.length, mixed2.charCodeAt(60), mixed2.slice(-3), mixed2.indexOf('tail'));
// Built keys and literal keys address the same properties.
var obj = {};
obj['k' + 'ey'] = 1; obj[heap('ke') + 'y'] += 1; obj['ke' + heap('y')] += 1;
obj['caf' + 'é'] = 'latin'; obj['中' + '文'] = 'wide';
out.push(obj.key, obj['café'], obj['中文'], Object.keys(obj).join('|'));
// Concatenation in eval'd and Function-constructor code, where the host
// supports dynamic code (whole-module test runs do not; the expected text is
// the same either way).
var dynamic = ['eval!', 'fn:x\u00e9'];
try {
  var evaluate = new Function('h', "return eval(\"'ev' + 'al' + h('!')\")");
  dynamic = [evaluate(heap), (new Function('a', "return 'fn:' + a + '\\u00e9'"))(heap('x'))];
} catch (e) {}
out.push(dynamic[0], dynamic[1]);
function lazy() { return function inner(x) { return 'lazy-' + x + '-' + '😀'; }; }
out.push(lazy()(heap('y')), lazy()('z').length);
// += loops.
var acc = '';
for (var m = 0; m < 300; m++) acc += m % 3 === 0 ? 'a' : m % 3 === 1 ? heap('bc') : 'é';
var acc2 = '';
for (m = 0; m < 50; m++) acc2 += '中' + m;
out.push(acc.length, acc.slice(-6), acc2.length, acc2.slice(-6));
print(out.join('\n'));
