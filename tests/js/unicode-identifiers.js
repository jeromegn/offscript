// Identifier characters added in Unicode 16 and 17 are accepted, both
// written literally and as escapes.
var Ᲊ = 1;
var \u{88F} = 2;
var partࢗ = 3;
var part\u{1ACF} = 4;
var \u{1C89}x = 5;
var literal᫏ = part\u{1ACF};
function check(actual, expected) {
  if (actual !== expected) throw new Error('unexpected ' + actual);
}
check(Ᲊ, 1);
check(\u{88F}, 2);
check(࢏, 2);
check(part\u0897, 3);
check(part᫏, 4);
check(literal᫏, 4);
check(\u1C89x, 5);
check(Ᲊx, 5);
print('unicode 16 and 17 identifiers ok');
