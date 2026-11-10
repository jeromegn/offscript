// String + Number and Number + String with integers written straight into
// the result: signs, -0, limits, kinds, ropes, literals and append buffers
// shared by several results.
var out = [];
var nums = [0, -0, 1, 9, 10, 99, -1, -10, 123456789, 999999999, 1000000000, -999999999, -1000000000,
  2147483647, -2147483648, 4294967296, 1.5, -0.25, 1e21, NaN, Infinity, -Infinity];
for (var i = 0; i < nums.length; i++) out.push('k' + nums[i], nums[i] + 'k');
out.push('' + 5, 5 + '', '' + -0, '' + 12);
var latin = 'été', wide = '中文';
out.push(latin + 42, 42 + latin, wide + -7, -7 + wide);
out.push((latin + 1).length, (wide + 123).charCodeAt(2), (1 + wide).charCodeAt(1));
var rope = 'r'.repeat(40) + 's'.repeat(40);
out.push((rope + 77).slice(-4), (77 + rope).slice(0, 4), (rope + 77).length);
// Results that share an append buffer must keep their own units.
var base = 'ab';
var grown = base + 'c';
var a = grown + 1, b = grown + 2, c = grown + 345, d = a + 6, e = a + 7;
out.push(grown, a, b, c, d, e);
var s = 'x';
var parts = [];
for (var j = 0; j < 30; j++) { s += j; parts.push(s); }
out.push(parts[3], parts[10], parts[29].length, s.slice(-6));
var t = '';
for (var j = 0; j < 12; j++) t = j + t;
out.push(t);
// Mixed with other values and in expressions.
var obj = { id: 7, type: 'click' };
out.push(obj.id + obj.type, obj.type + obj.id, 'n=' + (obj.id * 3) + '!', 'v' + (2 - 5), 'b' + true, 'u' + undefined);
var counts = {};
for (var k = 0; k < 2000; k++) counts['k' + (k * 7 % 97)] = (counts['k' + (k * 7 % 97)] || 0) + 1;
out.push(Object.keys(counts).length, counts.k0, counts['k' + 96]);
print(out.join(','));
