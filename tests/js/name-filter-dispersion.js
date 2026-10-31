function check(value, expected) {
  if (value !== expected) throw new Error('name filter mismatch: ' + value + ' / ' + expected);
}
var spelling = ['dispersion', 'Field'].join('');
var absent = ['dispersion', 'Missing'].join('');
var prototype = { inheritedDispersion: 9 };
function append(object, value) { object.dispersionField = value; return object; }
// Repeated same-site stores exercise the compact append fast path, whose
// inline filter producer must agree with all generic lookup consumers.
for (var i = 0; i < 200; i++) {
  var object = append(Object.create(prototype), i);
  check(object[spelling], i);
  check(spelling in object, true);
  check(absent in object, false);
  check(object.inheritedDispersion, 9);
  check(Object.keys(object).join(), spelling);
  var copy = Object.assign({}, object);
  check(copy[spelling], i);
  Object.defineProperty(object, 'otherDispersion', { value: 3, enumerable: true });
  check(object[spelling], i);
  check(delete object[spelling], true);
  check(spelling in object, false);
}
class Fields { dispersionField = 7; secondDispersion = 8; }
check(new Fields()[spelling], 7);
var parsed = JSON.parse('{"dispersionField":11,"secondDispersion":12}');
check(parsed[spelling], 11);
check(absent in parsed, false);
let lexicalDispersion = 17;
check(lexicalDispersion, 17);
