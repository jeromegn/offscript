// ToInt32 in the runtime: bitwise operators on boxed Numbers (array
// elements, properties), the fs_number_int32 split, and the non-Number
// conversions that still go through ToNumber (strings, booleans, null,
// undefined, objects with valueOf, BigInt errors).
var nums = [0, -0, 1.9, -1.9, 2147483647, 2147483648, -2147483648, -2147483649,
  4294967296 + 5, -4294967296 - 5, 1e19, -1e19, 2 ** 63, -(2 ** 63), 2 ** 64 + 2 ** 40,
  1e30, -1e30, 1.5e300, 5e-324, NaN, Infinity, -Infinity, 9.2e18, -9.3e18, 123456789.5];
var others = ["12", " -7 ", "0x10", "1e3", "abc", "", true, false, null, undefined,
  { valueOf: function () { return 2 ** 32 + 3; } }, [5], [], new Number(-9)];
function ops(a, b) {
  return [a & b, a | b, a ^ b, a << b, a >> b, a >>> b, ~a, a | 0, a >>> 0].join(",");
}
var out = [];
for (var i = 0; i < nums.length; i++) out.push(ops(nums[i], nums[(i * 7 + 3) % nums.length]));
print(out.join("|"));
out = [];
for (var i = 0; i < others.length; i++) out.push(ops(others[i], nums[i % nums.length]), ops(nums[i], others[i]));
print(out.join("|"));
var holder = { v: 3000000000.7 };
var acc = 0;
for (var k = 0; k < 2000; k++) { holder.v = holder.v * 1.0001 + k; acc = (acc ^ holder.v) + (holder.v >>> 3) | 0; }
print(acc);
var order = [];
var left = { valueOf: function () { order.push("L"); return 6; } };
var right = { valueOf: function () { order.push("R"); return 3; } };
print([left & right, left << right, ~left, order.join("")].join(" "));
var errors = [];
try { 1n | 1; } catch (e) { errors.push(e.constructor.name); }
try { ~Symbol(); } catch (e) { errors.push(e.constructor.name); }
try { Symbol() >>> 0; } catch (e) { errors.push(e.constructor.name); }
print([errors.join(","), (5n & 3n), ~5n, Math.imul(nums[6], nums[1]), Math.imul(2 ** 63, 3)].join(" "));
var s = String.fromCharCode(65 + 2 ** 32, 66.9, -1);
print([s.length, s.charCodeAt(0), s.charCodeAt(1), s.charCodeAt(2)].join(" "));
