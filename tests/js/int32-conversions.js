// ToInt32 and ToUint32 of Numbers, including the inline common case units use
// (numeric_locals::localize) and the general helper beyond 2^63.
var vals = [0, -0, 1.9, -1.9, 2147483648, -2147483649, 4294967296 + 5, 1e19, -1e19, 2**63, 2**64 + 2**40, 1e30, NaN, Infinity, -Infinity, 9.2e18, -9.3e18, 123456789.5];
function f(v) { v = +v; return [v | 0, v >>> 0, v & 255, v ^ 1, v << 3, v >> 1, ~v]; }
var out = []; for (var i = 0; i < vals.length; i++) out.push(f(vals[i]).join(' '));
print(out.join('|'));
function g(n) { var h = 0; for (var i = 0; i < n; i++) { h = (h * 31 + i * 2654435761) | 0; h ^= h >>> 7; } return h; }
print(g(1000));
