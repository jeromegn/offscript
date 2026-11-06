function check(ok) { if (!ok) throw new Error('oxc bigint literal'); }
function literals() {
  return [0n, 123_456n, 0xff_ffn, 0b1010_1010n, 0o123_456n, -999n,
    12345678901234567890123456789012345678901234567890123456789012345678901234567890n];
}
function* suspended() {
  return [12345678901234567890123456789012345678901234567890123456789012345678901234567890n,
    yield 1, 0x1_0000_0000_0000_0001n];
}
for (var i = 0; i < 4; i++) {
  var a = literals();
  check(a.join(',') === '0,123456,65535,170,42798,-999,12345678901234567890123456789012345678901234567890123456789012345678901234567890');
  a[0] = BigInt(1);
  check(literals()[0] === BigInt(0));
  var g = suspended();
  check(g.next().value === 1);
  var r = g.next(7);
  check(r.done && r.value[0] === literals()[6] && r.value[1] === 7 && r.value[2] === BigInt('18446744073709551617'));
}
print('oxc bigint literals ok');
