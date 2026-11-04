function check(value, expected) {
  if (value !== expected) throw value;
}
function control(n) {
  var sum = 0;
  for (var i = 0; i < n; i++) {
    if (i === 3) continue;
    if (i > 8) break;
    sum = sum + i;
  }
  var before = hoisted;
  if (n) { var hoisted = 7; }
  var j = 0;
  do { sum = sum + 2; j++; } while (j < 2);
  while (j > 0) { --j; sum = sum - 1; }
  switch (n) {
    case 0: sum = -1; break;
    case 12: sum = sum + 10;
    default: sum = sum + 1;
  }
  return (typeof absentTier0Name === 'undefined' && before === undefined)
    ? (sum | 0) : 999;
}
function scalarFlow(a, b) {
  var x = (a && b) || 9;
  return x + (a ? ~2 : +4) + (a != b ? 2 : 0);
}
check(control(12), 46);
check(control(0), -1);
check(scalarFlow(1, 3), 2);
check(scalarFlow(0, 3), 15);
for (var iteration = 0; iteration < 5; iteration++) check(control(12), 46);
print('tier0 control ok');
