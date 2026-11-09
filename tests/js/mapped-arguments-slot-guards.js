function check(value, expected, message) {
  if (value !== expected) throw new Error(message + ': ' + value);
}
function wide(a0, a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12, a13, a14, a15, a16, a17, a18, a19, a20, a21, a22, a23, a24, a25, a26, a27, a28, a29, a30, a31, a32, a33, a34, a35, a36, a37, a38, a39) {
  a0 = 100; a31 = 131; a39 = 139;
  return { args: arguments, read: function() { return a0 + a31 + a39; },
    set: function(value) { a39 = value; } };
}
var result = wide(0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39);
check(result.args.length, 40, 'large actual list');
check(result.args[0], 100, 'first slot');
check(result.args[31], 131, 'indexed scope slot');
check(result.args[39], 139, 'last slot');
check(result.read(), 370, 'captured formals');
result.args[31] = 231;
check(result.read(), 470, 'mapped write');
delete result.args[31]; result.args[31] = 331;
check(result.read(), 470, 'deleted index detached');
Object.defineProperty(result.args, '39', { value: 339, writable: false });
check(result.read(), 670, 'descriptor update writes formal');
result.set(439);
check(result.read(), 770, 'captured formal stays writable');
check(result.args[39], 339, 'nonwritable index detached');
JAWSM.collectGarbage();
check(result.read(), 770, 'mapping survives collection');
print('mapped arguments slot guards ok');
