// `s[i]` with a Number index reads the string's own element directly
// (fs_string_element_code); other keys and indices take the general read.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}
var flat = ['ab', 'cé'].join(''), literal = 'xyz', wide = ['中', 'x'].join('');
var rope = flat;
for (var r = 0; r < 6; r++) rope = rope + rope;
function read(s, i) { return s[i]; }
for (var round = 0; round < 3; round++) {
  check(read(flat, 0) + read(flat, 3) + read(literal, 2) + read(wide, 0) + read(rope, 129), 'aéz中b', 'elements');
  check(read(flat, -0), 'a', 'negative zero');
  check(read(flat, 4), undefined, 'past the end');
  check(read(flat, -1), undefined, 'negative');
  check(read(flat, 1.5), undefined, 'fraction');
  check(read(flat, NaN), undefined, 'NaN');
  check(read(flat, '1'), 'b', 'string key');
  check(read(flat, 'length'), 4, 'length');
}
String.prototype['-1'] = 'minus one';
String.prototype['1.5'] = 'fraction';
check(read(flat, -1), 'minus one', 'inherited negative key');
check(read(flat, 1.5), 'fraction', 'inherited fraction key');
check(read(flat, 1), 'b', 'own element shadows');
delete String.prototype['-1'];
delete String.prototype['1.5'];
var total = 0;
for (var i = 0; i < flat.length; i++) total += flat[i].charCodeAt(0);
check(total, 97 + 98 + 99 + 233, 'loop over elements');
print('ok');
