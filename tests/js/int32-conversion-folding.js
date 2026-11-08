function check(value, expected, label) {
  if (value !== expected) throw new Error(label + ': ' + value);
}

// Keep a proven numeric operand alongside literal conversion sites. Quick
// compilation of eval must also preserve modulo, truncation and shift masks.
function literals(x) {
  var n = x | 0;
  return [n ^ 4294967297, n ^ -4294967297, n | 2147483648,
          n ^ 9223372036854777856, n ^ -9223372036854777856,
          n ^ 1e300, n ^ 1.7976931348623157e308,
          n ^ 19342813113834064647815168,
          n ^ 2.9, n ^ -2.9, n << 4294967329,
          ((n >>> 0) | 0), ((n | 0) >>> 0)];
}
check(literals(0).join(), '1,-1,-2147483648,2048,-2048,0,0,-2147483648,2,-2,0,0,0', 'literal conversions');
check(literals(-1).slice(-2).join(), '-1,4294967295', 'signed and unsigned round trips');

function dynamic(x) { var n = x + 0; return (n | 0); }
check(dynamic(NaN), 0, 'NaN');
check(dynamic(Infinity), 0, 'infinity');
check(dynamic(-Infinity), 0, 'negative infinity');
check(dynamic(-0), 0, 'negative zero');
check(dynamic(4294967297), 1, 'dynamic modulo');
check(dynamic({valueOf: function() { return 2.9; }}), 2, 'object coercion');

var indirect = globalThis.eval;
if (typeof indirect === 'function') {
  check(indirect('(' + literals.toString() + ')(0).join()'), literals(0).join(), 'eval literals');
}
print('int32 conversion folding ok');
