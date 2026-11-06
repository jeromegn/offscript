function assertEqual(actual, expected) {
  if (actual !== expected) throw new Error('expected ' + expected + ', got ' + actual);
}
function arithmetic(a, b) { var c; c = a * 2 + b; return c; }
function branch(a) { if (a) return 17; else return 23; }
function loop(a) { var sum = 0; while (a > 0) { sum = sum + a; a = a - 1; } return sum; }
function hoisted(a) { if (a) { var x = 9; } return x; }
function mapped(a) { arguments[0] = a + 1; return a; }
function duplicate(a, a) { return arguments[0] + ':' + a; }
function method(a) { return a.value(2) + a['value'](3); }
function callOrder(a) { return a.callee(a.argument()); }
function logical(a, b) { return (a && b || a) ?? b; }
function unary(a) { return typeof missingNativeName + ':' + (-a) + ':' + (~a) + ':' + (!a); }
function strings() { return '\uD800' + '\0' + '\uDC00'; }
function forLoop(a) { var sum = 0; for (var j = 0; j < a; j++) sum += j; return sum; }
function updates(a) { var before = a++; var after = --a; return before + after + a; }
function propertyWrite(a) { a.x += 2; return ++a.x; }
function freshRegexp() { return /a+/ig; }
function regexpCall(a) { return /[x/]/.test(a); }
function thrown(a) { throw a; }
var arrow = a => a + 1;
var object = { x: 5, value(a) { return this.x + a; } };
var order = '';
var ordered = { get callee() { order += 'c'; return function(x) { order += 'f'; return x; }; }, argument() { order += 'a'; return 4; } };
// This shape intentionally remains on the general lowering path.
function fallback(a = 3) { return () => a; }
for (var i = 0; i < 4; i++) {
  assertEqual(arithmetic(3, 4), 10);
  assertEqual(branch(0), 23);
  assertEqual(branch(1), 17);
  assertEqual(loop(4), 10);
  assertEqual(forLoop(5), 10);
  assertEqual(updates(4), 12);
  assertEqual(propertyWrite({ x: 1 }), 4);
  try { thrown(73); } catch (error) { assertEqual(error, 73); }
  assertEqual(logical(0, 4), 0);
  assertEqual(logical(null, 4), 4);
  assertEqual(hoisted(false), undefined);
  assertEqual(hoisted(true), 9);
  assertEqual(mapped(4), 5);
  assertEqual(duplicate(2, 3), '2:3');
  assertEqual(method(object), 15);
  order = ''; assertEqual(callOrder(ordered), 4); assertEqual(order, 'caf');
  assertEqual(unary(2), 'undefined:-2:-3:false');
  assertEqual(strings().charCodeAt(0), 0xD800);
  assertEqual(strings().charCodeAt(2), 0xDC00);
  assertEqual(arrow(5), 6);
  var re = freshRegexp(); re.lastIndex = 3;
  assertEqual(freshRegexp().lastIndex, 0);
  assertEqual(freshRegexp().flags, 'gi');
  assertEqual(regexpCall('/'), true);
  assertEqual(fallback()(), 3);
}
print('oxc native lowering ok');
